//! 汇丰港币汇率：定时抓取、历史查询、按日存档、补录与 Fallback。
use crate::db::{self, now_str, today};
use crate::App;
use anyhow::{Context, Result};
use chrono::{NaiveDate, NaiveDateTime};
use finance_core::*;
use rusqlite::{params, Connection, OptionalExtension};
use rust_decimal::Decimal;
use std::time::{Duration, Instant};

pub const HSBC_URL: &str = "https://rbwm-api.hsbc.com.hk/digital-pws-tools-investments-eapi-prod-proxy/v1/investments/exchange-rate?locale=en_HK";

fn parse(body: &serde_json::Value, field: &str) -> Result<Vec<(Currency, Decimal, String)>> {
    let list = body["detailRates"].as_array().context("汇丰返回格式已改变")?;
    let mut out = vec![];
    for r in list {
        let Some(ccy) = r["ccy"].as_str().and_then(|s| s.parse::<Currency>().ok()) else { continue };
        let Some(rate) = r[field].as_str().and_then(|s| s.parse::<Decimal>().ok()).filter(|d| *d > Decimal::ZERO) else { continue };
        let at = r["lastUpdateDate"].as_str().unwrap_or_default();
        let Ok(when) = NaiveDateTime::parse_from_str(at.get(..19).unwrap_or(""), "%Y-%m-%d %H:%M:%S") else { continue };
        // 周末和假期汇丰不更新，沿用最近牌价；超过 5 天视为数据失效。
        if (today() - when.date()).num_days() > 5 { continue; }
        out.push((ccy, rate, at[..16].to_string()));
    }
    anyhow::ensure!(out.iter().any(|r| r.0 == Currency::Cny), "汇丰数据中没有有效的人民币汇率");
    Ok(out)
}

/// 抓取并保存今天的牌价。网络请求期间不占用数据库锁。
pub fn refresh(app: &App) -> Result<()> {
    let got = ureq::get(&app.cfg.hsbc_url).timeout(Duration::from_secs(15)).call().context("无法连接汇丰汇率接口")
        .and_then(|r| Ok(r.into_json::<serde_json::Value>()?)).and_then(|j| parse(&j, &app.cfg.rate_field));
    *app.last_fetch.lock().unwrap() = Some((Instant::now(), got.as_ref().err().map(|e| e.to_string())));
    let rates = got?;
    let mut c = app.db();
    let tx = c.transaction()?;
    for (ccy, rate, at) in rates {
        store(&tx, today(), ccy, rate, RateSource::Hsbc, &format!("汇丰 {} 牌价 {at}", field_label(&app.cfg.rate_field)))?;
    }
    tx.commit()?;
    Ok(())
}

pub fn field_label(f: &str) -> &str {
    match f { "ttSelRt" => "电汇卖出", "ttBuyRt" => "电汇买入", "bankSellRt" => "现钞卖出", "bankBuyRt" => "现钞买入", o => o }
}

/// 保存汇率，并更新仍在使用 Fallback 且未通过的申请。
pub fn store(c: &Connection, date: NaiveDate, ccy: Currency, rate: Decimal, source: RateSource, note: &str) -> Result<usize> {
    let n = c.execute("INSERT INTO fx_rates VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(date,currency) DO UPDATE SET rate=?3,source=?4,note=?5,fetched_at=?6 WHERE ?4='manual' OR source='hsbc'",
        params![date.to_string(), ccy.code(), rate.to_string(), source.code(), note, now_str()])?;
    if n == 0 { return Ok(0); }
    let list = db::payments(c, "p.txn_date=?1 AND p.currency=?2 AND p.rate_source='fallback' AND p.status IN('submitted','awaiting_evidence','final_review','returned','draft')",
        [date.to_string(), ccy.code().to_string()])?;
    for mut p in list.iter().cloned() {
        let old = p.rate.unwrap_or_default();
        (p.rate, p.rate_source, p.rate_note) = (Some(rate), source, note.to_string());
        p.version += 1;
        db::save(c, &p)?;
        db::event(c, &p.id, "系统", &format!("汇率由 Fallback {old} 更新为 {rate}（{note}）"))?;
    }
    Ok(list.len())
}

fn lookup(c: &Connection, date: NaiveDate, ccy: Currency) -> Result<Option<RateInfo>> {
    let row: Option<(String, String, String)> = c.query_row("SELECT rate,source,note FROM fx_rates WHERE date=?1 AND currency=?2",
        [date.to_string(), ccy.code().to_string()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
    row.map(|(r, s, note)| Ok(RateInfo { date, currency: ccy, rate: Some(r.parse()?), source: s.parse().map_err(anyhow::Error::msg)?, note })).transpose()
}

pub type Cache = std::sync::Mutex<std::collections::HashMap<Currency, (Instant, Option<History>)>>;

/// 汇丰的历史牌价：当天没有时是之前最近一天的。`fresh` 是可以接受多久以前查到的结果。
fn quote(app: &App, date: NaiveDate, ccy: Currency, fresh: Duration) -> Option<RateInfo> {
    // 历史接口只有卖出价，选了其他牌价时不能混用。
    if ccy == Currency::Hkd || app.cfg.rate_field != "ttSelRt" { return None; }
    let cache = || app.history.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((t, h)) = cache().get(&ccy) {
        // 刚失败过就不再让每个人都等一次超时。
        if t.elapsed() < if h.is_some() { fresh } else { Duration::from_secs(60) } { return h.as_ref()?.at(date, ccy); }
    }
    let got = ureq::get(&format!("{}{}", app.cfg.history_url, ccy.code())).timeout(Duration::from_secs(15)).call().map_err(anyhow::Error::from)
        .and_then(|r| Ok(r.into_json::<History>()?));
    if let Err(e) = &got { eprintln!("汇丰历史汇率查询失败（{}）: {e:#}", ccy.code()); }
    let got = got.ok();
    let r = got.as_ref().and_then(|h| h.at(date, ccy));
    cache().insert(ccy, (Instant::now(), got));
    r
}

pub fn resolve(app: &App, date: NaiveDate, ccy: Currency) -> Result<RateInfo> {
    if ccy == Currency::Hkd {
        return Ok(RateInfo { date, currency: ccy, rate: Some(Decimal::ONE), source: RateSource::Hkd, note: "港币无需折算".into() });
    }
    let stored = lookup(&app.db(), date, ccy)?;
    if date >= today() {
        if let Some(r) = stored { return Ok(r); }
        let cooling = app.last_fetch.lock().unwrap().as_ref().is_some_and(|(t, _)| t.elapsed() < Duration::from_secs(60));
        if date == today() && !cooling && refresh(app).is_ok() {
            if let Some(r) = lookup(&app.db(), date, ccy)? { return Ok(r); }
        }
    } else if stored.as_ref().is_none_or(|r| r.source != RateSource::Manual) {
        // 过去的日期以汇丰历史牌价为准：自己的存档是当天盘中的价，与收市后公布的可能差一点。
        match quote(app, date, ccy, Duration::from_secs(1800)) {
            Some(q) if q.date == date => {
                let rate = q.rate.context("没有汇率")?;
                if stored.as_ref().is_none_or(|r| r.rate != q.rate) {
                    let mut c = app.db();
                    let tx = c.transaction()?;
                    store(&tx, date, ccy, rate, q.source, &q.note)?;
                    tx.commit()?;
                }
                return Ok(lookup(&app.db(), date, ccy)?.unwrap_or(q));
            }
            q => {
                if let Some(r) = stored { return Ok(r); }
                if let Some(q) = q { return Ok(missing(date, ccy, &format!("汇丰在 {date} 没有牌价（最近 {} 为 {}）", q.date, q.rate.unwrap_or_default()))); }
            }
        }
    } else if let Some(r) = stored { return Ok(r); }
    Ok(missing(date, ccy, &format!("未查到 {date} 的汇丰汇率")))
}

fn missing(date: NaiveDate, ccy: Currency, why: &str) -> RateInfo {
    if ccy == Currency::Cny {
        RateInfo { date, currency: ccy, rate: FALLBACK_CNY.parse().ok(), source: RateSource::Fallback, note: format!("{why}，使用 Fallback {FALLBACK_CNY}") }
    } else {
        // 1.13 只对人民币有意义，套用到其他币种会严重算错。
        RateInfo { date, currency: ccy, rate: None, source: RateSource::Pending, note: format!("{why}，{} 请财务成员先补录", ccy.code()) }
    }
}

/// 最终审核前重新查一次。返回 Some 时必须由财务选定汇率。
pub fn check(app: &App, p: &Payment) -> Option<RateCheck> {
    p.check_rate(quote(app, p.txn_date, p.currency, Duration::from_secs(60)))
}

/// 给仍在使用 Fallback 的申请补查历史牌价，查到就更正（由 `store` 完成）。
pub fn correct(app: &App) -> Result<()> {
    let list = db::payments(&app.db(), "p.rate_source='fallback' AND p.status IN('submitted','awaiting_evidence','final_review','returned','draft')", [])?;
    let days: std::collections::BTreeSet<_> = list.iter().map(|p| (p.txn_date, p.currency.code())).collect();
    for (date, ccy) in days { resolve(app, date, ccy.parse().map_err(anyhow::Error::msg)?)?; }
    Ok(())
}

pub fn alert(app: &App, today_rate: &RateInfo) -> Option<String> {
    if today_rate.source != RateSource::Fallback { return None; }
    let why = app.last_fetch.lock().unwrap().as_ref().and_then(|(_, e)| e.clone()).unwrap_or_else(|| "尚无数据".into());
    Some(format!("当前未获取到汇丰实时汇率，人民币正在使用 Fallback 汇率 {FALLBACK_CNY}（{why}）"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_hsbc() {
        let at = db::now().format("%Y-%m-%d 09:00:00 +0800").to_string();
        let j = serde_json::json!({"detailRates":[{"ccy":"CNY","lastUpdateDate":at,"ttSelRt":"1.17390"},{"ccy":"USD","lastUpdateDate":at,"ttSelRt":""},{"ccy":"XXX"}]});
        let r = parse(&j, "ttSelRt").unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].1.to_string(), "1.17390");
        let old = serde_json::json!({"detailRates":[{"ccy":"CNY","lastUpdateDate":"2020-01-01 09:00:00 +0800","ttSelRt":"1.1"}]});
        assert!(parse(&old, "ttSelRt").is_err());
    }
}
