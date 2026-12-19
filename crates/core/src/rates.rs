//! 汇丰历史卖出价。客户端和服务端都会查询，解析规则只写在这里。
use crate::*;
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// 后面接币种代码，如 CNY。每天一条，约有三年；周日和公众假期没有记录。
pub const HISTORY_URL: &str = "https://rbwm-api.hsbc.com.hk/digital-pws-tools-investments-eapi-prod-proxy/v1/investments/exchange-rate/history?locale=en_HK&ccy=";

#[derive(Clone, Debug, Deserialize)]
pub struct History {
    ccy: String,
    #[serde(rename = "detailRateHistory")]
    days: Vec<Day>,
}
#[derive(Clone, Debug, Deserialize)]
struct Day {
    dt: String,
    #[serde(rename = "sellRt")]
    sell: String,
}

impl History {
    /// 当天的牌价；当天没有时返回之前最近一天的（一周以内），由 `date` 区分，是否采用由财务决定。
    pub fn at(&self, date: NaiveDate, ccy: Currency) -> Option<RateInfo> {
        if self.ccy != ccy.code() { return None; }
        self.days.iter().filter_map(|d| {
            let on = d.dt.get(..10)?.parse::<NaiveDate>().ok()?;
            let rate = d.sell.parse::<Decimal>().ok().filter(|r| *r > Decimal::ZERO)?;
            (on <= date && (date - on).num_days() <= 7).then(|| RateInfo { date: on, currency: ccy, rate: Some(rate), source: RateSource::Hsbc, note: format!("汇丰历史卖出价 {}", d.dt.get(..16).unwrap_or(&d.dt)) })
        }).max_by_key(|r| r.date)
    }
}

/// 最终审核前汇率需要财务决定。`options` 第一项是申请目前使用的汇率。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RateCheck {
    pub reason: String,
    pub options: Vec<RateInfo>,
}

impl Payment {
    /// 用刚查到的汇丰牌价核对。港币金额到分都相同就不打扰财务；1.13 不是牌价，一律要人看过。
    pub fn check_rate(&self, quote: Option<RateInfo>) -> Option<RateCheck> {
        if self.currency == Currency::Hkd { return None; }
        let exact = quote.as_ref().is_some_and(|q| q.date == self.txn_date);
        let differs = quote.as_ref().is_some_and(|q| self.total_hkd(q.rate) != self.total_hkd(self.rate));
        let reason = match (self.rate_source == RateSource::Fallback, &quote) {
            (true, Some(_)) if exact => format!("申请使用 Fallback {FALLBACK_CNY}，但汇丰有 {} 的牌价", self.txn_date),
            (true, Some(q)) => format!("汇丰在 {} 没有牌价，最近一次是 {}", self.txn_date, q.date),
            (true, None) => format!("仍未查到 {} 的汇丰牌价，申请使用 Fallback {FALLBACK_CNY}", self.txn_date),
            (false, Some(_)) if exact && differs => format!("申请使用的汇率与汇丰 {} 的牌价不一致", self.txn_date),
            _ => return None,
        };
        let mut options = vec![RateInfo { date: self.txn_date, currency: self.currency, rate: self.rate, source: self.rate_source, note: self.rate_note.clone() }];
        options.extend(quote.filter(|q| q.rate != self.rate));
        Some(RateCheck { reason, options })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(s: &str) -> NaiveDate { s.parse().unwrap() }
    fn history() -> History {
        serde_json::from_str(r#"{"ccy":"CNY","detailRateHistory":[
            {"dt":"2026-07-20 23:44:06 +0800","sellRt":"1.16540"},{"dt":"2026-10-24 15:21:24 +0800","sellRt":"1.18440"},
            {"dt":"2026-10-26 23:43:20 +0800","sellRt":"1.18350"},{"dt":"坏数据","sellRt":"9"},{"dt":"2026-10-27 23:43:20 +0800","sellRt":"0"}]}"#).unwrap()
    }
    #[test]
    fn past_dates_use_that_days_rate() {
        let at = |s: &str| history().at(d(s), Currency::Cny).map(|r| (r.date.to_string(), r.rate.unwrap().to_string()));
        assert_eq!(at("2026-07-20"), Some(("2026-07-20".into(), "1.16540".into())));
        assert_eq!(at("2026-10-25"), Some(("2026-10-24".into(), "1.18440".into())), "周日没有牌价，给出前一天供财务参考");
        assert_eq!(at("2026-10-27").unwrap().0, "2026-10-26", "无效的牌价不采用");
        assert_eq!(at("2026-08-20"), None, "太久以前的牌价没有参考价值");
        assert_eq!(history().at(d("2026-07-20"), Currency::Usd), None, "返回的币种不对");
    }
    #[test]
    fn finance_decides_only_when_the_rate_is_in_doubt() {
        let mut p = Payment::new("a".into(), Kind::Reimburse, d("2026-07-20"));
        p.delivery_fee = "65".parse().unwrap();
        let set = |p: &mut Payment, r: &str, s| (p.rate, p.rate_source) = (Some(r.parse().unwrap()), s);
        let q = |s: &str| history().at(d(s), Currency::Cny);
        set(&mut p, "1.1654", RateSource::Hsbc);
        assert_eq!(p.check_rate(q("2026-07-20")), None);
        assert_eq!(p.check_rate(None), None, "已核实过的牌价，汇丰暂时连不上也能通过");
        set(&mut p, "1.17", RateSource::Manual);
        assert_eq!(p.check_rate(q("2026-07-20")).unwrap().options.len(), 2);
        set(&mut p, "1.13", RateSource::Fallback);
        assert_eq!(p.check_rate(None).unwrap().options.len(), 1);
        p.txn_date = d("2026-10-25");
        let c = p.check_rate(q("2026-10-25")).unwrap();
        assert!(c.reason.contains("没有牌价") && c.options[1].rate == Some("1.1844".parse().unwrap()), "{c:?}");
        set(&mut p, "1.17", RateSource::Manual);
        assert_eq!(p.check_rate(q("2026-10-25")), None, "财务已录入，没有当日牌价可比");
    }
}
