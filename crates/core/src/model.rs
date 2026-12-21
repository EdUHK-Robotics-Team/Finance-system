use chrono::NaiveDate;
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// 无法取得当日汇丰人民币汇率时使用的兜底汇率。
pub const FALLBACK_CNY: &str = "1.13";

macro_rules! choices {
    ($name:ident { $($var:ident => $code:literal, $label:literal;)+ }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name { $(#[serde(rename = $code)] $var),+ }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$var),+];
            /// 存入数据库和导出文件的稳定代码。
            pub fn code(self) -> &'static str { match self { $($name::$var => $code),+ } }
            pub fn label(self) -> &'static str { match self { $($name::$var => $label),+ } }
        }
        impl FromStr for $name {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, String> {
                match s { $($code => Ok($name::$var),)+ _ => Err(format!("未知的 {}: {s}", stringify!($name))) }
            }
        }
    };
}

choices!(Platform {
    Pinduoduo => "PDD", "拼多多";
    Taobao => "TB", "淘宝";
    Jd => "JD", "京东";
    Tmall => "TM", "天猫";
    Lcsc => "LC", "立创商城 / JLCPCB";
    Other => "OT", "其他";
});
choices!(Currency {
    Hkd => "HKD", "港币 HKD";
    Cny => "CNY", "人民币 RMB";
    Usd => "USD", "美元 USD";
    Eur => "EUR", "欧元 EUR";
    Gbp => "GBP", "英镑 GBP";
    Jpy => "JPY", "日元 JPY";
});
choices!(PayMethod {
    WechatHk => "wechat_hk", "WeChat Pay HK";
    AlipayHk => "alipay_hk", "AlipayHK";
    Weixin => "weixin", "微信支付";
    Alipay => "alipay", "支付宝";
    Card => "card", "信用卡";
});
choices!(Kind {
    Reimburse => "reimburse", "报销";
    Purchase => "purchase", "采购申请";
});
choices!(Status {
    Draft => "draft", "草稿";
    Submitted => "submitted", "采购待批";
    AwaitingEvidence => "awaiting_evidence", "待补凭证";
    FinalReview => "final_review", "最终审核";
    Approved => "approved", "已通过";
    // 只由 Payment::stage 得出，用于显示和筛选；数据库和接口里仍是 approved，旧客户端才读得懂。
    Sent => "sent", "已提交部门";
    Paid => "paid", "已报销";
    Returned => "returned", "退回修改";
    Rejected => "rejected", "已拒绝";
});
// 财务把已通过的申请交给哪个部门报销。
choices!(Department {
    Mit => "MIT", "MIT";
    Ses => "SES", "SES";
});
choices!(EvidenceKind {
    Delivered => "delivered", "物流已送达截图";
    Payment => "payment", "付款记录截图";
    Photo => "photo", "实物照片";
});
choices!(RateSource {
    Pending => "pending", "待锁定";
    Hkd => "hkd", "港币";
    Hsbc => "hsbc", "汇丰当日";
    Manual => "manual", "财务录入";
    Fallback => "fallback", "Fallback";
});
choices!(Action {
    Submit => "submit", "提交";
    Withdraw => "withdraw", "撤回修改";
    Approve => "approve", "通过";
    Return => "return", "退回修改";
    Reject => "reject", "拒绝";
    MarkPaid => "mark_paid", "标记为已报销";
});

impl Currency {
    /// 学校表格与同学日常使用的写法。
    pub fn display_code(self) -> &'static str {
        if self == Currency::Cny { "RMB" } else { self.code() }
    }
}

impl Status {
    pub fn owner_can_edit(self) -> bool {
        matches!(self, Status::Draft | Status::Returned | Status::AwaitingEvidence)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Spec {
    pub name: String,
    pub value: String,
}

/// 一个具体型号，对应 34-1.1。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sku {
    pub specs: Vec<Spec>,
    pub qty: u32,
    /// 实付金额 ÷ 数量，只供内部保存，读写请用 `paid` 和 `set_paid`。乘回数量再舍入到分就是实付金额，
    /// 所以旧数据和旧客户端仍然算得对。None 表示还没有填写；赠品请明确填 0。
    pub unit_price: Option<Decimal>,
    #[serde(default)]
    pub url: String,
}

impl Default for Sku {
    fn default() -> Self {
        Sku { specs: vec![Spec::default(); 3], qty: 1, unit_price: None, url: String::new() }
    }
}

impl Sku {
    pub fn amount(&self) -> Decimal {
        round2(self.unit_price.unwrap_or_default() * Decimal::from(self.qty))
    }
    /// 这个型号实际付了多少（全部数量）。
    pub fn paid(&self) -> Option<Decimal> { self.unit_price.map(|_| self.amount()) }
    pub fn set_paid(&mut self, paid: Option<Decimal>) {
        // 服务端（包括已发布的版本）最多接受 8 位小数；数量不超过一百万时，误差总小于半分。
        self.unit_price = paid.map(|a| (round2(a) / Decimal::from(self.qty.max(1))).round_dp(8));
    }
    /// 改数量不影响已经付的钱。
    pub fn set_qty(&mut self, qty: u32) {
        let paid = self.paid();
        self.qty = qty;
        self.set_paid(paid);
    }
    pub fn spec_text(&self) -> String {
        self.specs.iter().map(|s| s.value.trim()).filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" / ")
    }
}

/// 一个商品链接，对应 34-1。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Product {
    pub title: String,
    pub url: String,
    pub skus: Vec<Sku>,
}

impl Default for Product {
    fn default() -> Self {
        Product { title: String::new(), url: String::new(), skus: vec![Sku::default()] }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvidenceMeta {
    pub id: String,
    pub kind: EvidenceKind,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub at: String,
    pub actor: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct User {
    pub id: i64,
    pub email: String,
    pub name: String,
    pub abbr: String,
    pub is_finance: bool,
    pub is_admin: bool,
    /// 系统管理员：管理员能做的都能做，另外只有他们能修改成员身份。
    #[serde(default)]
    pub is_sysadmin: bool,
}

/// 可以互相叠加的身份。都没有就是普通队员。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Roles { pub finance: bool, pub admin: bool, pub sysadmin: bool }

impl User {
    /// 能使用管理功能。只有系统管理员能改身份，其余两者一样。
    pub fn is_manager(&self) -> bool { self.is_admin || self.is_sysadmin }
    pub fn roles(&self) -> Roles { Roles { finance: self.is_finance, admin: self.is_admin, sysadmin: self.is_sysadmin } }
}
impl Roles {
    pub fn labels(self) -> Vec<&'static str> {
        [(self.sysadmin, "系统管理员"), (self.admin, "管理员"), (self.finance, "财务")].into_iter().filter(|x| x.0).map(|x| x.1).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub user: User,
    pub disabled: bool,
    /// 登录过，已绑定 Google 账号。
    #[serde(default)]
    pub bound: bool,
}
impl Member {
    pub fn edit(&self) -> MemberEdit { MemberEdit { name: self.user.name.clone(), abbr: self.user.abbr.clone(), disabled: self.disabled } }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MemberEdit { pub name: String, pub abbr: String, pub disabled: bool }

/// 管理操作。带 `was` 的要与服务器上的现状一致，避免盖掉别人刚做的修改。
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum AdminOp {
    /// 每行一位：邮箱,姓名,缩写（可空）。新成员一律是普通成员。
    AddMembers { lines: String },
    SaveMember { id: i64, was: MemberEdit, now: MemberEdit },
    ResetLogin { id: i64 },
    SetRoles { changes: Vec<RoleChange> },
    AddCategory { name: String },
    SaveCategory { was: Category, now: Category },
    Backup,
    RefreshRate,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Health { pub ok: bool, pub text: String }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AuditEntry { pub at: String, pub actor: String, pub text: String }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CategoryUse { pub category: Category, pub count: i64 }
/// 只发给管理员和系统管理员。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdminInfo {
    pub two_factor: bool,
    pub codes_left: i64,
    /// 管理操作还能用多少秒；0 表示要先输入动态码。
    pub unlocked: u64,
    pub members: Vec<Member>,
    pub categories: Vec<CategoryUse>,
    pub backup: Health,
    pub fx: Health,
    pub audit: Vec<AuditEntry>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct CodeRequest { pub code: String }
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum TwoFactorOp { Start, Enable { code: String }, NewCodes { code: String }, Disable { code: String } }
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TwoFactorReply {
    pub secret: String,
    /// 验证器扫描的内容。
    pub uri: String,
    pub codes: Vec<String>,
    /// 存成 txt 的恢复码。
    pub text: String,
}

/// 0.3.0-rc.5 的客户端使用。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Members {
    pub list: Vec<Member>,
    /// 操作者开启了两步验证，修改时要带动态码。
    pub needs_code: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoleChange {
    pub id: i64,
    /// 操作者看到的原身份；与现在不同就拒绝，避免盖掉别人刚做的修改。
    pub was: Roles,
    pub now: Roles,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct SetRoles {
    pub changes: Vec<RoleChange>,
    #[serde(default)]
    pub code: String,
}

/// 财务的一次提交：勾选的一批算一次，每个部门各自从 1 开始连续计数。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Submission {
    pub department: Department,
    pub no: i64,
    pub at: String,
    pub actor: String,
}
impl Submission {
    pub fn label(&self) -> String { format!("{} 第 {} 次", self.department.label(), self.no) }
}
/// 某个部门已经提交过几次。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DepartmentCount { pub department: Department, pub last: i64 }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubmitItem { pub id: String, pub version: i64, pub seen: String }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SubmitRequest {
    pub department: Department,
    /// 操作者确认时看到的次数；别人刚提交过就会不同，要重新确认。
    pub no: i64,
    pub items: Vec<SubmitItem>,
}

/// 一起导出的申请若都属于同一次提交，返回那一次。
pub fn same_submission(ps: &[Payment]) -> Option<&Submission> {
    let first = ps.first()?.submission.as_ref()?;
    ps.iter().all(|p| p.submission.as_ref().is_some_and(|s| (s.department, s.no) == (first.department, first.no))).then_some(first)
}

/// 一笔付款，对应编号 34。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Payment {
    pub id: String,
    pub kind: Kind,
    pub platform: Platform,
    pub platform_other: String,
    pub txn_date: NaiveDate,
    pub currency: Currency,
    pub pay_method: PayMethod,
    pub card_no: String,
    pub products: Vec<Product>,
    pub delivery_fee: Decimal,
    /// 优惠券、满减等差额，减免填负数，使合计与实际付款一致。
    pub adjustment: Decimal,
    pub note: String,
    /// 报销领域的 ID，用于统计花销占比；None 表示没有选，或由不认识这个字段的旧客户端写出。
    #[serde(default)]
    pub category: Option<String>,

    // 以下字段只由服务端写入。
    pub owner_id: i64,
    pub owner_name: String,
    pub owner_abbr: String,
    pub status: Status,
    pub seq: Option<i64>,
    pub rate: Option<Decimal>,
    pub rate_source: RateSource,
    pub rate_note: String,
    pub purchase_approved: bool,
    /// 采购获批时的港币金额，供终审对比。
    pub approved_hkd: Option<Decimal>,
    /// 最近一次提交给部门；退回修改后清空，以前的提交保留在记录里。
    #[serde(default)]
    pub submission: Option<Submission>,
    pub evidence: Vec<EvidenceMeta>,
    pub events: Vec<Event>,
    pub version: i64,
    pub rev: i64,
    pub updated_at: String,
}

/// 导出表格中的一行。
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub code: String,
    pub title: String,
    pub spec: String,
    pub url: String,
    pub qty: Option<u32>,
    pub amount: Decimal,
    pub hkd: Option<Decimal>,
}

impl Line {
    pub fn description(&self) -> String {
        let mut s = self.title.clone();
        if !self.spec.is_empty() {
            s.push_str(" — ");
            s.push_str(&self.spec);
        }
        if let Some(q) = self.qty.filter(|q| *q > 1) {
            s.push_str(&format!(" ×{q}"));
        }
        s
    }
}

pub fn round2(d: Decimal) -> Decimal {
    d.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}

pub fn money(d: Decimal) -> String {
    let s = format!("{:.2}", round2(d).abs());
    let (int, frac) = s.split_once('.').unwrap();
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{}{out}.{frac}", if round2(d) < Decimal::ZERO { "-" } else { "" })
}

impl Payment {
    pub fn new(id: String, kind: Kind, today: NaiveDate) -> Self {
        Payment {
            id, kind,
            platform: Platform::Taobao,
            platform_other: String::new(),
            txn_date: today,
            currency: Currency::Cny,
            pay_method: PayMethod::AlipayHk,
            card_no: String::new(),
            products: vec![Product::default()],
            delivery_fee: Decimal::ZERO,
            adjustment: Decimal::ZERO,
            note: String::new(),
            category: None,
            owner_id: 0,
            owner_name: String::new(),
            owner_abbr: String::new(),
            status: Status::Draft,
            seq: None,
            rate: None,
            rate_source: RateSource::Pending,
            rate_note: String::new(),
            purchase_approved: false,
            approved_hkd: None,
            submission: None,
            evidence: vec![],
            events: vec![],
            version: 0,
            rev: 0,
            updated_at: String::new(),
        }
    }

    /// 复制申请人可编辑的字段；其余字段以服务器为准。
    pub fn copy_editable_from(&mut self, n: &Payment) {
        self.kind = n.kind;
        self.platform = n.platform;
        self.platform_other = n.platform_other.clone();
        self.txn_date = n.txn_date;
        self.currency = n.currency;
        self.pay_method = n.pay_method;
        self.card_no = n.card_no.clone();
        self.products = n.products.clone();
        self.delivery_fee = n.delivery_fee;
        self.adjustment = n.adjustment;
        self.note = n.note.clone();
        // 旧客户端不带这个字段，不能因此清掉已选的领域。
        if n.category.is_some() { self.category = n.category.clone(); }
    }

    /// 卡号只留后四位；不是信用卡付款就清空，避免带着上一笔的卡号。
    pub fn tidy_card(&mut self) { self.card_no = if self.pay_method == PayMethod::Card { last4(&self.card_no) } else { String::new() }; }

    /// 采购还没获批：钱没有付，所以没有付款方式、交易日期、运费、优惠和凭证。获批后才填写。
    pub fn before_purchase(&self) -> bool { self.kind == Kind::Purchase && !self.purchase_approved }

    /// 保存前去掉不该有的内容。
    pub fn tidy(&mut self) {
        self.tidy_card();
        if self.before_purchase() { (self.delivery_fee, self.adjustment) = (Decimal::ZERO, Decimal::ZERO); }
    }

    /// 采购获批前没有交易日期，先用首次提交当天，编号和预估汇率都以它为准；取得编号后不再自动改变。
    pub fn date_purchase(&mut self, today: NaiveDate) {
        if self.before_purchase() && self.seq.is_none() && self.txn_date != today {
            self.txn_date = today;
            (self.rate, self.rate_source, self.rate_note) = (None, RateSource::Pending, String::new());
        }
    }

    /// 可编辑内容是否相同，忽略服务器保存时去掉的首尾空格、多余的卡号等。
    pub fn same_content(&self, other: &Payment) -> bool {
        let norm = |x: &Payment| {
            let mut p = Payment::new(String::new(), x.kind, x.txn_date);
            p.copy_editable_from(x);
            p.purchase_approved = x.purchase_approved;
            p.tidy();
            for s in [&mut p.platform_other, &mut p.note].into_iter()
                .chain(p.products.iter_mut().flat_map(|q| [&mut q.title, &mut q.url].into_iter().chain(q.skus.iter_mut().map(|k| &mut k.url)))) {
                *s = s.trim().to_string();
            }
            p
        };
        norm(self) == norm(other)
    }

    /// 例：20261217-TB-STZ-34
    pub fn code(&self) -> Option<String> {
        self.seq.map(|n| format!("{}-{}-{}-{n}", self.txn_date.format("%Y%m%d"), self.platform.code(), self.owner_abbr))
    }

    pub fn platform_label(&self) -> String {
        if self.platform == Platform::Other { format!("其他：{}", self.platform_other) } else { self.platform.label().into() }
    }

    pub fn pay_label(&self) -> String {
        if self.before_purchase() { return "尚未付款".into(); }
        if self.pay_method == PayMethod::Card { format!("信用卡 {}", last4(&self.card_no)) } else { self.pay_method.label().into() }
    }

    pub fn title(&self) -> String {
        let first = self.products.iter().map(|p| p.title.trim()).find(|t| !t.is_empty()).unwrap_or("未命名");
        if self.products.len() > 1 { format!("{first} 等 {} 件商品", self.products.len()) } else { first.into() }
    }

    /// 按原币计算的付款合计，应与付款截图一致。
    pub fn total(&self) -> Decimal {
        self.products.iter().flat_map(|p| &p.skus).map(Sku::amount).sum::<Decimal>()
            + round2(self.delivery_fee) + round2(self.adjustment)
    }

    /// 按 34 / 34-1 / 34-1.1 / 34-delivery 规则展开。链接下只有一个型号时直接使用 34-1。
    /// 港币逐行四舍五入到分，合计为各行之和，保证表格能加得平。
    pub fn lines(&self, rate: Option<Decimal>) -> Vec<Line> {
        let n = self.seq.map(|s| s.to_string()).unwrap_or_else(|| "?".into());
        let hkd = |a: Decimal| rate.map(|r| round2(a * r));
        let mut out = vec![];
        for (i, p) in self.products.iter().enumerate() {
            for (j, s) in p.skus.iter().enumerate() {
                let code = if p.skus.len() == 1 { format!("{n}-{}", i + 1) } else { format!("{n}-{}.{}", i + 1, j + 1) };
                let amount = s.amount();
                out.push(Line {
                    code,
                    title: p.title.trim().into(),
                    spec: s.spec_text(),
                    url: if s.url.is_empty() { p.url.clone() } else { s.url.clone() },
                    qty: Some(s.qty),
                    amount,
                    hkd: hkd(amount),
                });
            }
        }
        for (amount, suffix, title) in [
            (self.delivery_fee, "delivery", "Delivery fee"),
            (self.adjustment, "adj", "Discount / adjustment"),
        ] {
            let amount = round2(amount);
            if !amount.is_zero() {
                out.push(Line {
                    code: format!("{n}-{suffix}"),
                    title: title.into(),
                    spec: String::new(),
                    url: String::new(),
                    qty: None,
                    amount,
                    hkd: hkd(amount),
                });
            }
        }
        out
    }

    pub fn total_hkd(&self, rate: Option<Decimal>) -> Option<Decimal> {
        rate?;
        Some(self.lines(rate).iter().filter_map(|l| l.hkd).sum())
    }

    /// 财务核对的是哪一份内容：版本、状态、汇率、金额和每张凭证。任何一项变化，这个值都会不同。
    /// 凭证增减不改变 `version`，所以必须单独列入。
    pub fn seen(&self) -> String {
        let mut ev: Vec<String> = self.evidence.iter().map(|e| format!("{}:{}:{}", e.kind.code(), e.id, e.sha256)).collect();
        ev.sort();
        format!("{}|{}|{:?}|{:?}|{}", self.version, self.status.code(), self.rate.map(|r| r.normalize()), self.total_hkd(self.rate), ev.join(","))
    }

    pub fn missing_evidence(&self) -> Vec<EvidenceKind> {
        EvidenceKind::ALL.iter().copied().filter(|k| !self.evidence.iter().any(|e| e.kind == *k)).collect()
    }

    /// 同一张图片不能充当两类凭证。
    pub fn duplicate_evidence(&self) -> Option<String> {
        self.evidence.iter().enumerate().find_map(|(i, a)| {
            self.evidence[..i].iter().find(|b| b.sha256 == a.sha256 && b.kind != a.kind)
                .map(|b| format!("“{}”和“{}”是同一张图片，请更换", b.kind.label(), a.kind.label()))
        })
    }

    /// 疑似与另一笔申请是同一次付款时，返回相同之处。只用于提醒：两次金额相同的购买是正常的。
    /// `waiting` 是还没上传的付款截图（申请 ID、SHA-256），离线时也要能比较。
    pub fn similar(&self, other: &Payment, waiting: &[(String, String)]) -> Option<&'static str> {
        fn shots<'a>(p: &'a Payment, waiting: &'a [(String, String)]) -> impl Iterator<Item = &'a str> {
            p.evidence.iter().filter(|e| e.kind == EvidenceKind::Payment).map(|e| e.sha256.as_str())
                .chain(waiting.iter().filter(|w| w.0 == p.id).map(|w| w.1.as_str()))
        }
        if other.id == self.id || other.status == Status::Rejected { return None; }
        if shots(self, waiting).any(|a| shots(other, waiting).any(|b| a == b)) { return Some("付款截图相同"); }
        let same = self.txn_date == other.txn_date && self.platform == other.platform && self.currency == other.currency
            && (self.platform != Platform::Other || self.platform_other.trim() == other.platform_other.trim());
        // 刚新建的空白草稿合计都是 0，不算重复。
        (same && !self.total().is_zero() && self.total() == other.total()).then_some("日期、平台、币种和金额都相同")
    }

    /// 提交前检查；返回全部问题，方便一次改完。
    pub fn problems(&self, today: NaiveDate) -> Vec<String> {
        let mut e = vec![];
        if self.platform == Platform::Other && self.platform_other.trim().is_empty() {
            e.push("请注明“其他”购买平台的名称".into());
        }
        if !self.before_purchase() && self.pay_method == PayMethod::Card && last4(&self.card_no).len() != 4 {
            e.push("信用卡支付需要注明卡号后四位".into());
        }
        if self.txn_date > today && !self.before_purchase() {
            e.push("交易日期不能晚于今天".into());
        }
        if self.products.is_empty() {
            e.push("至少需要一个商品".into());
        }
        for (i, p) in self.products.iter().enumerate() {
            let at = format!("商品 {}", i + 1);
            if p.title.trim().is_empty() {
                e.push(format!("{at}：请填写 Title"));
            }
            if looks_truncated(&p.title) {
                e.push(format!("{at}：Title 以省略号结尾，请填写商品页上的完整标题"));
            }
            // 商品可能已下架，所以链接可以留空；但填了就必须能用，免得把别的文字当成链接。
            if !p.url.trim().is_empty() && !is_url(&p.url) {
                e.push(format!("{at}：购买链接无效，请更正（http/https）或留空"));
            }
            if p.skus.is_empty() {
                e.push(format!("{at}：至少需要一个型号"));
            }
            for (j, s) in p.skus.iter().enumerate() {
                let at = format!("{at} 型号 {}", j + 1);
                if s.spec_text().is_empty() {
                    e.push(format!("{at}：至少填写 1 项选型"));
                }
                if s.qty == 0 {
                    e.push(format!("{at}：数量必须大于 0"));
                }
                let amount = if self.before_purchase() { "预计金额" } else { "实付金额" };
                match s.unit_price {
                    None => e.push(format!("{at}：未填写{amount}（赠品请填 0）")),
                    Some(p) if p < Decimal::ZERO => e.push(format!("{at}：{amount}不能为负数")),
                    _ => {}
                }
            }
        }
        if self.delivery_fee < Decimal::ZERO {
            e.push("运费不能为负数".into());
        }
        if self.total() <= Decimal::ZERO {
            e.push("付款合计必须大于 0".into());
        }
        e
    }

    /// 推荐填写但不阻止提交的内容。
    pub fn suggestions(&self) -> Vec<String> {
        let category = self.category.is_none().then(|| "推荐选择报销领域，用于统计花销占比".to_string());
        let coupon = (self.platform == Platform::Pinduoduo && self.adjustment < Decimal::ZERO)
            .then(|| "拼多多的平台减免请直接算进各型号的实付；确认是付款时另外用的券，才填优惠".to_string());
        category.into_iter().chain(coupon).chain(self.products.iter().enumerate()
            .filter(|(_, p)| p.url.trim().is_empty() && (p.skus.is_empty() || p.skus.iter().any(|s| !is_url(&s.url))))
            .map(|(i, _)| format!("商品 {}：推荐填写购买链接，方便财务核对；商品已下架可以留空", i + 1)))
            .collect()
    }

    /// 显示用的状态：已通过的申请交给部门后，显示为“已提交部门”。
    pub fn stage(&self) -> Status { if self.status == Status::Approved && self.submission.is_some() { Status::Sent } else { self.status } }

    /// 能否提交给部门。已提交过的可以再交，例如选错部门或被部门退回。
    pub fn can_submit_to_department(&self, actor: &User) -> Result<(), String> {
        if !actor.is_finance { return Err("需要财务权限".into()); }
        if self.status != Status::Approved { return Err(format!("“{}”状态下不能提交给部门", self.status.label())); }
        Ok(())
    }

    /// 状态机。返回执行动作后的状态，或说明为什么不能执行。
    pub fn next(&self, action: Action, actor: &User, note: &str) -> Result<Status, String> {
        use Status::*;
        let owner = actor.id == self.owner_id;
        match action {
            Action::Submit | Action::Withdraw if !owner => return Err("只有申请人本人可以执行此操作".into()),
            // 所有财务成员都可以审核，包括自己的申请。
            Action::Approve | Action::Return | Action::Reject | Action::MarkPaid if !actor.is_finance => return Err("需要财务权限".into()),
            _ => {}
        }
        if matches!(action, Action::Return | Action::Reject) && note.trim().is_empty() {
            return Err("请填写原因".into());
        }
        if matches!(action, Action::Submit | Action::Approve) {
            if let Some(e) = self.duplicate_evidence() { return Err(e); }
        }
        let complete = self.missing_evidence().is_empty();
        let missing = || {
            let m: Vec<_> = self.missing_evidence().iter().map(|k| k.label()).collect();
            format!("还缺少凭证：{}", m.join("、"))
        };
        match (action, self.status) {
            (Action::Submit, Draft | Returned | AwaitingEvidence) => {
                if self.before_purchase() {
                    Ok(Submitted)
                } else if complete {
                    Ok(FinalReview)
                } else if self.status == AwaitingEvidence {
                    Err(missing())
                } else {
                    Ok(AwaitingEvidence)
                }
            }
            (Action::Withdraw, Submitted | FinalReview) => Ok(Draft),
            (Action::Approve, Submitted) => Ok(AwaitingEvidence),
            (Action::Approve, FinalReview) if !complete => Err(missing()),
            (Action::Approve, FinalReview) => Ok(Approved),
            (Action::Return, Submitted | FinalReview | Approved) => Ok(Returned),
            (Action::Reject, Submitted | FinalReview | AwaitingEvidence) => Ok(Rejected),
            (Action::MarkPaid, Approved) if self.submission.is_none() => Err("请先提交给部门，再标记为已报销。如果没有这个按钮，请更新客户端".into()),
            (Action::MarkPaid, Approved) => Ok(Paid),
            _ => Err(format!("“{}”状态下不能{}", self.status.label(), action.label())),
        }
    }
}

/// 登录令牌只能发往加密的地址。http 仅限本机，且必须解析出主机名再比较，
/// 免得 http://127.0.0.1.evil.com 或 http://localhost@evil.com 混进来。
pub fn server_ok(s: &str) -> bool {
    let (local, rest) = match (s.strip_prefix("https://"), s.strip_prefix("http://")) { (Some(r), _) => (false, r), (_, Some(r)) => (true, r), _ => return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || s.contains(|c: char| c.is_whitespace() || c == '@' || c == '\\') { return false; }
    let name = match host.rsplit_once(':') { Some((h, port)) if port.parse::<u16>().is_ok() => h, _ => host };
    !local || matches!(name, "127.0.0.1" | "localhost" | "[::1]")
}

/// 卡号只需要后四位来核对，完整卡号不该留在任何地方。
pub fn last4(card: &str) -> String {
    let d: Vec<char> = card.chars().filter(char::is_ascii_digit).collect();
    d[d.len().saturating_sub(4)..].iter().collect()
}

pub fn is_url(s: &str) -> bool {
    let s = s.trim();
    s.strip_prefix("https://").or_else(|| s.strip_prefix("http://"))
        .is_some_and(|r| r.len() > 3 && r.contains('.') && !r.contains(char::is_whitespace))
}

/// 订单列表里的标题常被截成“…”，FO 需要完整标题。
pub fn looks_truncated(title: &str) -> bool {
    let t = title.trim_end();
    ["…", "...", "。。。", "⋯"].iter().any(|s| t.ends_with(s))
}

/// 淘宝、拼多多的“分享”会带一段口令文字，这里只取出其中的链接。
pub fn extract_url(s: &str) -> Option<String> {
    let start = s.find("https://").or_else(|| s.find("http://"))?;
    let url: String = s[start..].chars()
        .take_while(|c| c.is_ascii() && !c.is_ascii_whitespace() && !matches!(c, '"' | '<' | '>'))
        .collect();
    is_url(&url).then_some(url)
}

/// 姓名写作“常用名 姓”，缩写取常用名前两个字母加姓的首字母：Steven Zhang → STZ。
/// 被占用时依次尝试其他组合，先保留姓。
pub fn make_abbr(name: &str, taken: &[String]) -> String {
    let words: Vec<String> = name.split(|c: char| !c.is_ascii_alphabetic()).filter(|w| !w.is_empty())
        .map(str::to_ascii_uppercase).collect();
    let all: String = words.concat();
    let first = words.first().cloned().unwrap_or_default();
    let last = words.last().cloned().unwrap_or_default();
    let take = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    let pad = |s: String| format!("{s:X<3}");
    let mut tries = vec![];
    if !all.is_empty() {
        if words.len() > 1 {
            let n = first.len().min(2);
            tries.push(pad(take(&first, 2) + &take(&last, 3 - n)));
            tries.push(pad(take(&first, 1) + &take(&last, 2)));
        }
        tries.push(pad(take(if first.len() >= 3 { &first } else { &all }, 3)));
    }
    let base = tries.first().map(|s| take(s, 2)).unwrap_or_else(|| "M".into());
    tries.extend((1..1000).map(|n| if n < 10 { format!("{base}{n}") } else { format!("{}{n}", take(&base, 1)) }));
    tries.into_iter().find(|t| !taken.iter().any(|x| x.eq_ignore_ascii_case(t))).unwrap()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RateInfo {
    pub date: NaiveDate,
    pub currency: Currency,
    pub rate: Option<Decimal>,
    pub source: RateSource,
    pub note: String,
}

// ---------- API 报文 ----------

#[derive(Debug, Serialize, Deserialize)]
pub struct AuthConfig {
    pub client_id: String,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct GoogleLogin {
    pub code: String,
    pub verifier: String,
    pub redirect_uri: String,
    pub nonce: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub token: String,
    pub user: User,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct SyncResponse {
    pub rev: i64,
    /// 数据库实例标识；从备份恢复后会改变，客户端据此丢弃旧缓存重新同步。
    pub epoch: String,
    pub me: User,
    pub payments: Vec<Payment>,
    pub deleted: Vec<String>,
    /// 非空时所有客户端都显示横幅。
    pub fx_alert: Option<String>,
    /// 备份连续失败时的提示，只发给财务和管理员。
    #[serde(default)]
    pub backup_alert: Option<String>,
    pub today_rate: RateInfo,
    /// 仅发给财务成员；尚未设置时为空。
    #[serde(default)]
    pub budget: Option<Budget>,
    /// 各部门已提交的次数，仅发给财务成员。
    #[serde(default)]
    pub submitted: Vec<DepartmentCount>,
    /// 全部领域，包括已停用的（旧申请仍要显示名称）。
    #[serde(default)]
    pub categories: Vec<Category>,
    /// 能正常使用的最低客户端版本；更旧的客户端会提示更新。
    #[serde(default)]
    pub min_client: String,
    /// 客户端更新到的版本不能超过它；系统管理员据此得知服务端是否需要升级。
    #[serde(default)]
    pub server_version: String,
}

/// 报销领域。由管理员设定；不删除，只停用，旧申请才能一直显示名称。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Category {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub archived: bool,
}

pub fn category_name<'a>(list: &'a [Category], id: Option<&str>) -> Option<&'a str> {
    list.iter().find(|c| Some(c.id.as_str()) == id).map(|c| c.name.as_str())
}

/// 财务更改一笔申请的领域。
#[derive(Debug, Serialize, Deserialize)]
pub struct SetCategory {
    pub category: String,
    pub version: i64,
}

/// 某个领域的花销。
#[derive(Clone, Debug, PartialEq)]
pub struct CategorySpend {
    /// None 为未分类。
    pub id: Option<String>,
    pub count: usize,
    pub paid: Decimal,
    pub pending: Decimal,
}
impl CategorySpend {
    pub fn total(&self) -> Decimal { self.paid + self.pending }
}

/// 团队预算（港币）。只计入交易日期不早于 `since` 的付款，换年度时改起始日即可。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Budget {
    pub total: Decimal,
    pub since: NaiveDate,
    #[serde(default)]
    pub updated_by: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct BudgetSummary {
    pub paid: Decimal,
    /// 已提交但还没有报销完成的付款，按状态分组。
    pub stages: Vec<(Status, usize, Decimal)>,
    pub pending: Decimal,
    pub pending_count: usize,
    /// 没有汇率、未能计入金额的笔数。
    pub unpriced: usize,
    /// 各领域的花销，金额从高到低；合计等于 paid + pending。
    pub categories: Vec<CategorySpend>,
}

/// 在途 = 已提交且未报销（含退回修改中的）；草稿和已拒绝的不计。
pub fn budget_summary<'a>(since: Option<NaiveDate>, payments: impl IntoIterator<Item = &'a Payment>) -> BudgetSummary {
    const STAGES: [Status; 6] = [Status::Submitted, Status::AwaitingEvidence, Status::Returned, Status::FinalReview, Status::Approved, Status::Sent];
    let mut s = BudgetSummary { stages: STAGES.map(|x| (x, 0, Decimal::ZERO)).to_vec(), ..Default::default() };
    for p in payments.into_iter().filter(|p| since.is_none_or(|d| p.txn_date >= d)) {
        let stage = s.stages.iter_mut().find(|x| x.0 == p.stage());
        if stage.is_none() && p.status != Status::Paid { continue; }
        let hkd = p.total_hkd(p.rate).unwrap_or_else(|| { s.unpriced += 1; Decimal::ZERO });
        match stage {
            Some(x) => { x.1 += 1; x.2 += hkd; s.pending += hkd; s.pending_count += 1; }
            None => s.paid += hkd,
        }
        let i = s.categories.iter().position(|c| c.id == p.category).unwrap_or_else(|| {
            s.categories.push(CategorySpend { id: p.category.clone(), count: 0, paid: Decimal::ZERO, pending: Decimal::ZERO });
            s.categories.len() - 1
        });
        let c = &mut s.categories[i];
        c.count += 1;
        if p.status == Status::Paid { c.paid += hkd } else { c.pending += hkd }
    }
    s.categories.sort_by(|a, b| b.total().cmp(&a.total()).then_with(|| a.id.cmp(&b.id)));
    s
}
#[derive(Debug, Serialize, Deserialize)]
pub struct ActionRequest {
    pub action: Action,
    pub note: String,
    pub version: i64,
    /// 财务操作必填：操作者屏幕上那份内容的 `Payment::seen()`。
    #[serde(default)]
    pub seen: Option<String>,
    /// 提交时：申请人的客户端自己查到的汇率，服务端只用来核对。终审时：财务核对后选定的汇率。
    #[serde(default)]
    pub rate: Option<Decimal>,
}
/// 财务为某一天补录汇率。
#[derive(Debug, Serialize, Deserialize)]
pub struct ManualRate {
    pub date: NaiveDate,
    pub currency: Currency,
    pub rate: Decimal,
    pub note: String,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(s: &str) -> Decimal { s.parse().unwrap() }
    #[test]
    fn budget_counts_only_open_and_paid_in_period() {
        let day = |s: &str| s.parse::<NaiveDate>().unwrap();
        let mk = |status, date: &str, price: &str, rate: Option<&str>| {
            let mut p = Payment::new("x".into(), Kind::Reimburse, day(date));
            p.products = vec![Product { skus: vec![Sku { unit_price: Some(d(price)), ..Default::default() }], ..Default::default() }];
            p.status = status;
            p.rate = rate.map(d);
            p
        };
        let ps = [mk(Status::Paid, "2026-09-01", "100", Some("1")), mk(Status::Paid, "2026-08-31", "999", Some("1")), mk(Status::Approved, "2026-10-01", "50", Some("1.2")),
            mk(Status::Returned, "2026-10-02", "10", Some("1")), mk(Status::Submitted, "2026-10-02", "7", None), mk(Status::Draft, "2026-10-01", "500", Some("1")), mk(Status::Rejected, "2026-10-01", "500", Some("1"))];
        let s = budget_summary(Some(day("2026-09-01")), &ps);
        assert_eq!((s.paid, s.pending, s.pending_count, s.unpriced), (d("100"), d("70"), 3, 1));
        assert_eq!(s.stages.iter().map(|x| x.1).sum::<usize>(), 3);
        assert_eq!(budget_summary(None, &ps).paid, d("1099"));
    }
    #[test]
    fn similar_payments_are_pointed_out() {
        let mk = |id: &str, price: &str| {
            let mut p = Payment::new(id.into(), Kind::Reimburse, "2026-10-01".parse().unwrap());
            p.products = vec![Product { skus: vec![Sku { unit_price: Some(d(price)), ..Default::default() }], ..Default::default() }];
            p
        };
        let shot = |sha: &str, kind| EvidenceMeta { id: sha.into(), kind, sha256: sha.into(), size: 1 };
        let (a, b) = (mk("a", "10"), mk("b", "10.00"));
        assert!(a.similar(&b, &[]).unwrap().contains("金额"));
        assert_eq!(a.similar(&a, &[]), None, "不和自己比较");
        assert_eq!(mk("a", "0").similar(&mk("b", "0"), &[]), None, "空白草稿");
        let changes: [fn(&mut Payment); 5] = [|p| p.status = Status::Rejected, |p| p.delivery_fee = Decimal::ONE, |p| p.currency = Currency::Usd,
            |p| p.platform = Platform::Other, |p| p.txn_date = "2026-10-02".parse().unwrap()];
        for (i, f) in changes.iter().enumerate() {
            let mut x = b.clone();
            f(&mut x);
            assert_eq!(a.similar(&x, &[]), None, "第 {i} 种");
        }
        // 金额不同但付款截图相同；还没上传的截图也算。
        let (mut x, mut y) = (a.clone(), mk("b", "99"));
        y.evidence.push(shot("s1", EvidenceKind::Payment));
        x.evidence.push(shot("s1", EvidenceKind::Photo));
        assert_eq!(x.similar(&y, &[]), None, "只比较付款截图");
        assert_eq!(x.similar(&y, &[("a".into(), "s1".into())]), Some("付款截图相同"));
        assert_eq!(x.similar(&y, &[("c".into(), "s1".into())]), None, "别的申请的截图");
        x.evidence.push(shot("s1", EvidenceKind::Payment));
        assert_eq!(x.similar(&y, &[]), Some("付款截图相同"));
        y.status = Status::Rejected;
        assert_eq!(x.similar(&y, &[]), None);
    }
    #[test]
    fn tokens_only_go_to_safe_servers() {
        for ok in ["https://finance.example.com", "https://a.b:8443/x", "http://127.0.0.1:8080", "http://localhost:8080/", "http://[::1]:80", "http://localhost"] { assert!(server_ok(ok), "{ok}"); }
        for no in ["http://finance.example.com", "http://192.168.1.5:8080", "http://127.0.0.1.evil.com", "http://localhost@evil.com", "http://localhost:x@evil.com", "http://localhost\\@evil.com", "http://localhost.evil.com:80", "https://", "ftp://a.com", "finance.example.com", ""] { assert!(!server_ok(no), "{no}"); }
    }
    #[test]
    fn only_the_last_four_card_digits_are_kept() {
        assert_eq!([last4("0000 1111 2222 3456"), last4("**** 3456"), last4("12"), last4("")], ["3456", "3456", "12", ""]);
        let mut full = Payment::new("a".into(), Kind::Reimburse, "2026-12-01".parse().unwrap());
        (full.pay_method, full.card_no) = (PayMethod::Card, "0000111122223456".into());
        assert_eq!(full.pay_label(), "信用卡 3456", "旧记录导出时也要遮住");
        let mut kept = full.clone();
        kept.tidy_card();
        assert!(full.same_content(&kept), "服务器去掉多余卡号不算冲突");
    }
    #[test]
    fn spending_is_grouped_by_category() {
        let mk = |cat: Option<&str>, status, hkd: &str| {
            let mut p = sample();
            p.products = vec![Product { skus: vec![Sku { unit_price: Some(d(hkd)), ..Default::default() }], ..Default::default() }];
            p.delivery_fee = Decimal::ZERO;
            (p.category, p.status, p.rate) = (cat.map(Into::into), status, Some(Decimal::ONE));
            p
        };
        let ps = [mk(Some("mech"), Status::Paid, "100"), mk(Some("mech"), Status::Approved, "20"), mk(Some("elec"), Status::FinalReview, "300"),
            mk(None, Status::Paid, "5"), mk(Some("elec"), Status::Draft, "999"), mk(Some("daily"), Status::Rejected, "999")];
        let s = budget_summary(None, &ps);
        let got: Vec<_> = s.categories.iter().map(|c| (c.id.as_deref(), c.count, c.paid, c.pending)).collect();
        assert_eq!(got, [(Some("elec"), 1, d("0"), d("300")), (Some("mech"), 2, d("100"), d("20")), (None, 1, d("5"), d("0"))]);
        assert_eq!(s.categories.iter().map(CategorySpend::total).sum::<Decimal>(), s.paid + s.pending);
    }
    #[test]
    fn older_client_keeps_the_category() {
        let mut p = sample();
        p.category = Some("mech".into());
        let mut v = serde_json::to_value(&p).unwrap();
        v.as_object_mut().unwrap().remove("category");
        p.copy_editable_from(&serde_json::from_value(v).unwrap());
        assert_eq!(p.category.as_deref(), Some("mech"));
        let mut n = p.clone();
        n.category = Some("elec".into());
        p.copy_editable_from(&n);
        assert_eq!(p.category.as_deref(), Some("elec"));
    }
    fn sku(v: &str, qty: u32, price: &str) -> Sku {
        Sku { specs: vec![Spec { name: "规格".into(), value: v.into() }], qty, unit_price: Some(d(price)), url: String::new() }
    }
    fn sample() -> Payment {
        let mut p = Payment::new("x".into(), Kind::Reimburse, "2026-12-17".parse().unwrap());
        p.seq = Some(34);
        p.owner_id = 1;
        p.owner_abbr = "STE".into();
        p.products = vec![
            Product { title: "螺母".into(), url: "https://a.com/1".into(), skus: vec![sku("M2", 10, "0.35"), sku("M3", 2, "1")] },
            Product { title: "电机".into(), url: "https://a.com/2".into(), skus: vec![sku("2006", 1, "199")] },
        ];
        p.delivery_fee = d("8");
        p
    }
    fn user(id: i64, fin: bool) -> User {
        User { id, email: String::new(), name: "n".into(), abbr: "N".into(), is_finance: fin, is_admin: false, is_sysadmin: false }
    }

    #[test]
    fn numbering_follows_team_rule() {
        let p = sample();
        assert_eq!(p.code().unwrap(), "20261217-TB-STE-34");
        let codes: Vec<_> = p.lines(None).into_iter().map(|l| l.code).collect();
        assert_eq!(codes, ["34-1.1", "34-1.2", "34-2", "34-delivery"]);
        assert_eq!(p.total(), d("212.50"));
    }
    #[test]
    fn hkd_is_sum_of_rounded_lines() {
        let p = sample();
        // 3.5*1.1739=4.11, 2*..=2.35, 199*..=233.61, 8*..=9.39
        assert_eq!(p.total_hkd(Some(d("1.1739"))), Some(d("249.46")));
    }
    #[test]
    fn final_review_requires_three_images() {
        let mut p = sample();
        let (me, fin) = (user(1, false), user(2, true));
        assert_eq!(p.next(Action::Submit, &me, ""), Ok(Status::AwaitingEvidence));
        p.status = Status::AwaitingEvidence;
        assert!(p.next(Action::Submit, &me, "").unwrap_err().contains("实物照片"));
        for k in EvidenceKind::ALL {
            p.evidence.push(EvidenceMeta { id: k.code().into(), kind: *k, sha256: k.code().into(), size: 0 });
        }
        assert_eq!(p.next(Action::Submit, &me, ""), Ok(Status::FinalReview));
        p.status = Status::FinalReview;
        assert!(p.next(Action::Approve, &me, "").is_err());
        assert_eq!(p.next(Action::Approve, &user(1, true), ""), Ok(Status::Approved), "财务可以审核自己的申请");
        assert_eq!(p.next(Action::Approve, &fin, ""), Ok(Status::Approved));
        assert!(p.next(Action::Return, &fin, " ").is_err());
        p.evidence[2].sha256 = p.evidence[0].sha256.clone();
        assert!(p.next(Action::Approve, &fin, "").unwrap_err().contains("同一张图片"));
        p.evidence.pop();
        assert!(p.next(Action::Approve, &fin, "").is_err());
    }
    #[test]
    fn department_comes_between_approval_and_payment() {
        let (me, fin) = (user(1, false), user(2, true));
        let mut p = sample();
        p.status = Status::FinalReview;
        assert!(p.can_submit_to_department(&fin).is_err(), "还没通过");
        p.status = Status::Approved;
        assert!(p.can_submit_to_department(&me).is_err());
        assert_eq!((p.can_submit_to_department(&fin), p.stage()), (Ok(()), Status::Approved));
        assert!(p.next(Action::MarkPaid, &fin, "").unwrap_err().contains("部门"));
        let sent = |department, no| Some(Submission { department, no, at: String::new(), actor: String::new() });
        p.submission = sent(Department::Mit, 2);
        assert_eq!((p.stage(), p.next(Action::MarkPaid, &fin, "")), (Status::Sent, Ok(Status::Paid)));
        assert_eq!(p.can_submit_to_department(&fin), Ok(()), "可以再次提交");
        // 旧客户端不认识新状态，接口里不能出现。
        assert_eq!(serde_json::to_value(&p).unwrap()["status"], "approved");
        let s = budget_summary(None, [&p]);
        assert_eq!((s.stages[5].1, s.pending_count), (1, 1), "提交部门后仍是在途");

        let mut q = p.clone();
        assert_eq!(same_submission(&[p.clone(), q.clone()]).unwrap().label(), "MIT 第 2 次");
        q.submission = sent(Department::Ses, 2);
        assert_eq!(same_submission(&[p.clone(), q.clone()]), None);
        q.submission = None;
        assert_eq!(same_submission(&[p, q]), None);
        assert_eq!(same_submission(&[]), None);
    }
    #[test]
    fn purchase_needs_approval_first() {
        let mut p = sample();
        p.kind = Kind::Purchase;
        assert_eq!(p.next(Action::Submit, &user(1, false), ""), Ok(Status::Submitted));
        p.purchase_approved = true;
        assert_eq!(p.next(Action::Submit, &user(1, false), ""), Ok(Status::AwaitingEvidence));
    }
    #[test]
    fn purchase_has_no_payment_details_until_approved() {
        let today: NaiveDate = "2026-12-21".parse().unwrap();
        let mut p = sample();
        p.kind = Kind::Purchase;
        (p.pay_method, p.adjustment, p.txn_date) = (PayMethod::Card, d("-1"), "2026-12-01".parse().unwrap());
        assert!(p.problems(today).is_empty(), "还没付款，不问卡号：{:?}", p.problems(today));
        assert_eq!(p.pay_label(), "尚未付款");
        let old = p.clone();
        p.tidy();
        assert!(p.delivery_fee.is_zero() && p.adjustment.is_zero());
        assert!(old.same_content(&p), "服务器去掉运费和优惠不算冲突");
        (p.seq, p.rate, p.rate_source) = (None, Some(d("1.1")), RateSource::Hsbc);
        p.date_purchase(today);
        assert_eq!((p.txn_date, p.rate), (today, None), "日期变了，汇率要重新查");
        p.seq = Some(9);
        p.date_purchase("2026-12-25".parse().unwrap());
        assert_eq!(p.txn_date, today, "取得编号后日期不再自动改变");

        p.purchase_approved = true;
        assert_eq!(p.problems(today).len(), 1, "批准后要填卡号");
        let mut paid = p.clone();
        paid.delivery_fee = d("8");
        paid.tidy();
        assert_eq!(paid.delivery_fee, d("8"));
        assert!(!paid.same_content(&p), "批准后运费不同就是不同内容");
    }
    #[test]
    fn paid_amount_survives_any_quantity() {
        let mut s = Sku::default();
        assert_eq!(s.paid(), None);
        for (qty, paid) in [(3, "10.01"), (7, "51.29"), (999_983, "0.01"), (999_983, "99999.99"), (999_999, "51.29"), (1_000_000, "99999.99"), (1, "0")] {
            s.qty = qty;
            s.set_paid(Some(d(paid)));
            let s: Sku = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
            assert_eq!(s.paid(), Some(d(paid)), "{qty} 件共 {paid}");
            assert!(s.unit_price.unwrap().scale() <= 8);
        }
        (s.qty, s.unit_price) = (2, Some(d("12.5")));
        assert_eq!(s.paid(), Some(d("25")), "旧申请按单价填写");
        s.set_qty(4);
        assert_eq!(s.paid(), Some(d("25")));
        // 只有一行时，港币与整笔直接换算一致。
        let mut p = Payment::new("a".into(), Kind::Reimburse, "2026-07-20".parse().unwrap());
        p.products[0].skus[0].qty = 3;
        p.products[0].skus[0].set_paid(Some(d("51.29")));
        assert_eq!(p.total_hkd(Some(d("1.13"))), Some(d("57.96")));
    }
    #[test]
    fn validation() {
        let today = "2026-12-17".parse().unwrap();
        let mut p = sample();
        assert!(p.problems(today).is_empty(), "{:?}", p.problems(today));
        p.products[0].skus[0].specs[0].value.clear();
        p.products[0].skus[1].unit_price = None;
        p.pay_method = PayMethod::Card;
        p.products[1].title = "大疆 M2006 直流无刷减速电…".into();
        assert_eq!(p.problems(today).len(), 4);
    }
    #[test]
    fn product_link_is_recommended_not_required() {
        let today = "2026-12-17".parse().unwrap();
        let mut p = sample();
        assert_eq!(p.suggestions().len(), 1, "没有选领域时只提醒");
        assert!(p.problems(today).is_empty());
        p.category = Some("mech".into());
        assert!(p.suggestions().is_empty());
        p.products[0].url = " ".into();
        assert!(p.problems(today).is_empty(), "没有链接也能提交：{:?}", p.problems(today));
        assert_eq!(p.suggestions().len(), 1);
        assert!(p.suggestions()[0].starts_with("商品 1："));
        for s in &mut p.products[0].skus { s.url = "https://a.com/sku".into(); }
        assert!(p.suggestions().is_empty(), "每个型号都有链接时不必再提醒");
        p.products[0].url = "已下架".into();
        assert_eq!(p.problems(today).len(), 1, "填了就必须是有效链接");
    }
    #[test]
    fn abbreviations() {
        assert_eq!(make_abbr("Steven Zhang", &[]), "STZ");
        let taken = ["STZ", "SZH", "STE"].map(String::from);
        for (n, want) in ["STZ", "SZH", "STE", "ST1"].into_iter().enumerate() { assert_eq!(make_abbr("Stella Zhou", &taken[..n]), want); }
        assert_eq!(make_abbr("J Wong", &[]), "JWO");
        assert_eq!(make_abbr("Robotics", &[]), "ROB");
        assert_eq!(make_abbr("Li Wei", &[]), "LIW");
        assert_eq!(make_abbr("张三", &[]), "M1");
        assert_eq!(money(d("-1234567.5")), "-1,234,567.50");
    }
    #[test]
    fn share_text() {
        assert_eq!(extract_url("【淘宝】https://m.tb.cn/h.abc?tk=x1 「不锈钢螺丝」点击链接").as_deref(), Some("https://m.tb.cn/h.abc?tk=x1"));
        assert_eq!(extract_url("没有链接"), None);
    }
}
