//! 界面语言。`t!` 处理本程序写死的文字；这里处理来自共用代码和服务器的文字。
use finance_core::*;
pub use finance_i18n_macro::t;
use std::sync::atomic::{AtomicBool, Ordering};

static TRAD: AtomicBool = AtomicBool::new(false);
pub fn trad() -> bool { TRAD.load(Ordering::Relaxed) }
pub fn set_trad(on: bool) { TRAD.store(on, Ordering::Relaxed); }

/// 系统提示。不要用于标题、姓名、备注等用户内容。
pub fn tr(s: &str) -> String { if trad() { finance_i18n::to_hk(s) } else { s.into() } }

/// 系统记录与汇率说明。冒号后面是人写的原因或来源，保持原样。
pub fn tr_record(s: &str) -> String {
    const MANUAL: &str = " 录入：";
    if !trad() { return s.into(); }
    match (s.find(MANUAL), s.find('：')) {
        // “…（姓名 录入：来源）”：括号前是系统文字，姓名和来源不动。
        (Some(m), _) => { let i = s[..m].rfind('（').unwrap_or(0); format!("{}{}", tr(&s[..i]), s[i..].replacen(MANUAL, " 錄入：", 1)) }
        (None, Some(i)) => format!("{}{}", tr(&s[..i]), &s[i..]),
        _ => tr(s),
    }
}

/// 选项名称。
pub trait Show { fn show(self) -> String; }
macro_rules! show { ($($t:ty)*) => { $(impl Show for $t { fn show(self) -> String { tr(self.label()) } })* } }
show!(Platform Currency PayMethod Kind Status EvidenceKind Action);

pub fn platform(p: &Payment) -> String { if p.platform == Platform::Other { t!("其他：{}", p.platform_other) } else { p.platform.show() } }
pub fn pay(p: &Payment) -> String { if p.pay_method == PayMethod::Card { t!("信用卡 {}", last4(&p.card_no)) } else { p.pay_method.show() } }
pub fn title(p: &Payment) -> String {
    let first = p.products.iter().map(|x| x.title.trim()).find(|t| !t.is_empty()).unwrap_or(t!("未命名"));
    if p.products.len() > 1 { t!("{first} 等 {} 件商品", p.products.len()) } else { first.into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_our_own_words_are_converted() {
        set_trad(true);
        let name = "304不锈钢内六角螺丝钉【包邮】";
        assert_eq!(t!("“{name}”没有保存到服务器：{}", "张三"), "“304不锈钢内六角螺丝钉【包邮】”沒有儲存到伺服器：张三");
        assert_eq!(tr_record("退回修改：发票抬头不对"), "退回修改：发票抬头不对");
        assert_eq!(tr_record("提交 → 最终审核，汇率 1.17（张三 录入：汇丰截图）"), "提交 → 最終審核，匯率 1.17（张三 錄入：汇丰截图）");
        let mut p = Payment::new("x".into(), Kind::Reimburse, "2026-12-18".parse().unwrap());
        p.products[0].title = name.into();
        assert_eq!(title(&p), name);
        assert_eq!(t!("批准后再购买，备注请在一分钟内填好"), "批准後再購買，備註請在一分鐘內填好");
        set_trad(false);
        assert_eq!(t!("报销"), "报销");
    }
}
