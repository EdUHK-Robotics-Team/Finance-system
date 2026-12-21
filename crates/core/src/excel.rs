//! Excel 导出：逐行明细 + 按付款汇总。
use crate::{category_name, Category, Payment, RateSource};
use anyhow::{bail, Result};
use rust_decimal::{prelude::ToPrimitive, Decimal};
use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder, Formula, Workbook, Worksheet};

fn f(d: Decimal) -> f64 { d.to_f64().unwrap_or(0.0) }

fn header(ws: &mut Worksheet, cols: &[(&str, f64)]) -> Result<()> {
    let h = Format::new().set_bold().set_font_color(Color::White).set_background_color(Color::RGB(0x414F49))
        .set_align(FormatAlign::Center).set_align(FormatAlign::VerticalCenter).set_border(FormatBorder::Thin);
    for (i, (t, w)) in cols.iter().enumerate() {
        ws.write_with_format(0, i as u16, *t, &h)?;
        ws.set_column_width(i as u16, *w)?;
    }
    ws.set_row_height(0, 24)?;
    ws.set_freeze_panes(1, 0)?;
    Ok(())
}

/// 还没有提交给部门的留空。
fn sent(ws: &mut Worksheet, r: u32, p: &Payment) -> Result<()> {
    if let Some(s) = &p.submission { ws.write(r, 16, s.department.label())?; ws.write(r, 17, s.no)?; }
    Ok(())
}

pub fn export(payments: &[Payment], categories: &[Category]) -> Result<Vec<u8>> {
    let num = Format::new().set_num_format("#,##0.00;[Red]-#,##0.00");
    let rate_f = Format::new().set_num_format("0.0000##");
    let warn = Format::new().set_background_color(Color::RGB(0xFFE8B3)).set_font_color(Color::RGB(0x8A4B00));
    let bold = Format::new().set_bold().set_num_format("#,##0.00").set_border_top(FormatBorder::Thin);
    let wrap = Format::new().set_text_wrap().set_align(FormatAlign::Top);
    let category = |p: &Payment| category_name(categories, p.category.as_deref()).unwrap_or("未分类").to_string();
    let mut wb = Workbook::new();

    let ws = wb.add_worksheet().set_name("明细 Items")?;
    header(ws, &[("完整编号", 24.0), ("分项编号", 13.0), ("交易日期", 12.0), ("报销人", 18.0), ("购买平台", 18.0), ("Title", 30.0), ("选型", 30.0),
        ("数量", 7.0), ("币种", 7.0), ("实付(原币)", 12.0), ("汇率", 10.0), ("汇率来源", 12.0), ("HK$", 12.0), ("付款方式", 18.0), ("购买链接", 40.0), ("领域", 22.0), ("提交部门", 11.0), ("第几次提交", 12.0)])?;
    let mut r = 1;
    for p in payments {
        let Some(rate) = p.rate else { bail!("{} 还没有锁定汇率，不能导出", p.title()) };
        for l in p.lines(Some(rate)) {
            ws.write(r, 0, p.code().unwrap_or_default())?;
            ws.write(r, 1, &l.code)?;
            ws.write(r, 2, p.txn_date.to_string())?;
            ws.write(r, 3, format!("{} ({})", p.owner_name, p.owner_abbr))?;
            ws.write(r, 4, p.platform_label())?;
            ws.write_with_format(r, 5, &l.title, &wrap)?;
            ws.write_with_format(r, 6, &l.spec, &wrap)?;
            if let Some(q) = l.qty { ws.write(r, 7, q)?; }
            ws.write(r, 8, p.currency.display_code())?;
            ws.write_with_format(r, 9, f(l.amount), &num)?;
            ws.write_with_format(r, 10, f(rate), &rate_f)?;
            if p.rate_source == RateSource::Fallback { ws.write_with_format(r, 11, "Fallback 汇率", &warn)?; } else { ws.write(r, 11, p.rate_source.label())?; }
            ws.write_with_format(r, 12, f(l.hkd.unwrap_or_default()), &num)?;
            ws.write(r, 13, p.pay_label())?;
            ws.write_string(r, 14, &l.url)?;
            ws.write_string(r, 15, category(p))?;
            sent(ws, r, p)?;
            r += 1;
        }
    }
    let total: Decimal = payments.iter().filter_map(|p| p.total_hkd(p.rate)).sum();
    ws.write_with_format(r, 11, "合计 HK$", &bold)?;
    ws.write_formula_with_format(r, 12, Formula::new(format!("=SUM(M2:M{r})")).set_result(total.to_string()), &bold)?;
    if r > 1 { ws.autofilter(0, 0, r - 1, 17)?; }

    let ws = wb.add_worksheet().set_name("付款 Payments")?;
    header(ws, &[("完整编号", 24.0), ("编号", 8.0), ("类型", 10.0), ("交易日期", 12.0), ("报销人", 18.0), ("内容", 36.0), ("币种", 7.0), ("合计(原币)", 13.0),
        ("其中运费", 11.0), ("汇率", 10.0), ("汇率说明", 34.0), ("合计 HK$", 13.0), ("付款方式", 18.0), ("状态", 12.0), ("备注", 30.0), ("领域", 22.0), ("提交部门", 11.0), ("第几次提交", 12.0)])?;
    for (i, p) in payments.iter().enumerate() {
        let r = i as u32 + 1;
        ws.write(r, 0, p.code().unwrap_or_default())?;
        ws.write(r, 1, p.seq.unwrap_or_default())?;
        ws.write(r, 2, p.kind.label())?;
        ws.write(r, 3, p.txn_date.to_string())?;
        ws.write(r, 4, format!("{} ({})", p.owner_name, p.owner_abbr))?;
        ws.write(r, 5, p.title())?;
        ws.write(r, 6, p.currency.display_code())?;
        ws.write_with_format(r, 7, f(p.total()), &num)?;
        ws.write_with_format(r, 8, f(p.delivery_fee), &num)?;
        ws.write_with_format(r, 9, f(p.rate.unwrap_or_default()), &rate_f)?;
        if p.rate_source == RateSource::Fallback { ws.write_with_format(r, 10, &p.rate_note, &warn)?; } else { ws.write(r, 10, &p.rate_note)?; }
        ws.write_with_format(r, 11, f(p.total_hkd(p.rate).unwrap_or_default()), &num)?;
        ws.write(r, 12, p.pay_label())?;
        ws.write(r, 13, p.stage().label())?;
        ws.write(r, 14, &p.note)?;
        ws.write_string(r, 15, category(p))?;
        sent(ws, r, p)?;
    }
    let r = payments.len() as u32 + 1;
    ws.write_with_format(r, 10, "合计 HK$", &bold)?;
    ws.write_formula_with_format(r, 11, Formula::new(format!("=SUM(L2:L{r})")).set_result(total.to_string()), &bold)?;
    Ok(wb.save_to_buffer()?)
}
