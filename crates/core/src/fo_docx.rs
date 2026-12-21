//! 填写学校的 FO_Attachment.docx。直接在原模板的空白行内写入，保留全部版式。
use crate::{money, Payment};
use anyhow::{bail, ensure, Result};
use rust_decimal::Decimal;
use std::io::{Cursor, Read, Write};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

const TEMPLATE: &[u8] = include_bytes!("../assets/FO_Attachment.docx");
/// 模板第一栏只够写一两位数字，放不下完整编号，从同属 Particulars 的说明栏匀出宽度；表格总宽不变。
const GRID: &str = r#"<w:gridCol w:w="585"/><w:gridCol w:w="1135"/><w:gridCol w:w="5386"/>"#;
const WIDE_GRID: &str = r#"<w:gridCol w:w="2250"/><w:gridCol w:w="1135"/><w:gridCol w:w="3721"/>"#;
const EMPTY_RUN_END: &str = "</w:r></w:p></w:tc>";

fn esc(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect::<String>()
        .replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// 依次把文字写入该行每个单元格的最后一个（空）run。None 保持原样。
fn fill(row: &str, values: &[Option<String>], bold: bool) -> Result<String> {
    let mut cells = row.split("</w:tc>").map(|c| format!("{c}</w:tc>")).collect::<Vec<_>>();
    let tail = cells.pop().unwrap_or_default().replace("</w:tc>", "");
    ensure!(cells.len() == values.len(), "FO 模板列数不符：{} / {}", cells.len(), values.len());
    for (c, v) in cells.iter_mut().zip(values) {
        let Some(v) = v else { continue };
        let Some(head) = c.strip_suffix(EMPTY_RUN_END) else { bail!("FO 模板单元格结构已改变") };
        let b = if bold { "<w:b/><w:bCs/>" } else { "" };
        *c = format!("{head}</w:r><w:r><w:rPr><w:rFonts w:ascii=\"Arial\" w:hAnsi=\"Arial\" w:cs=\"Arial\" w:eastAsia=\"Microsoft YaHei\"/>{b}<w:sz w:val=\"16\"/><w:szCs w:val=\"16\"/></w:rPr><w:t xml:space=\"preserve\">{}</w:t>{EMPTY_RUN_END}", esc(v));
    }
    Ok(cells.concat() + &tail)
}

/// HK$ 栏分成“元”和“分”两格。
fn dollars_cents(d: Decimal) -> (String, String) {
    let m = money(d);
    let (a, b) = m.split_once('.').unwrap();
    (a.into(), b.into())
}

pub fn export(payments: &[Payment]) -> Result<Vec<u8>> {
    let mut zin = ZipArchive::new(Cursor::new(TEMPLATE))?;
    let mut doc = String::new();
    zin.by_name("word/document.xml")?.read_to_string(&mut doc)?;
    ensure!(doc.contains(GRID), "FO 模板栏宽已改变");
    // 只换第一处；后面那处是模板自带的修订记录。
    let doc = doc.replacen(GRID, WIDE_GRID, 1);

    let starts: Vec<usize> = doc.match_indices("<w:tr").filter(|(i, _)| matches!(doc.as_bytes()[i + 5], b' ' | b'>')).map(|(i, _)| i).collect();
    ensure!(starts.len() == 37, "FO 模板行数不符");
    let end = doc.rfind("</w:tr>").unwrap() + 7;
    let row = |i: usize| &doc[starts[i]..starts.get(i + 1).copied().unwrap_or(end)];

    let mut body: Vec<[Option<String>; 8]> = vec![];
    let mut total = Decimal::ZERO;
    for p in payments {
        let Some(rate) = p.rate else { bail!("{} 还没有锁定汇率，不能导出", p.title()) };
        for (j, l) in p.lines(Some(rate)).into_iter().enumerate() {
            let hkd = l.hkd.unwrap_or_default();
            total += hkd;
            let (d, c) = dollars_cents(hkd);
            body.push([
                (j == 0).then(|| p.code().unwrap_or_default()), Some(l.code.clone()), Some(l.description()),
                Some(p.currency.display_code().into()), Some(money(l.amount)), Some(rate.normalize().to_string()), Some(d), Some(c),
            ]);
        }
    }
    let blank = row(2);
    let mut table = String::new();
    // 超过一页时让两行表头在每页重复。
    for i in 0..2 {
        table += &row(i).replace("<w:tblHeader w:val=\"0\"/>", "<w:tblHeader w:val=\"1\"/>");
    }
    for v in &body {
        table += &fill(blank, v, false)?.replace("<w:cantSplit w:val=\"0\"/>", "<w:cantSplit w:val=\"1\"/>");
    }
    for _ in body.len()..34 {
        table += blank;
    }
    let (d, c) = dollars_cents(total);
    table += &fill(row(36), &[None, None, Some(d), Some(c)], true)?;
    let doc = format!("{}{table}{}", &doc[..starts[0]], &doc[end..]);

    let mut out = ZipWriter::new(Cursor::new(vec![]));
    for i in 0..zin.len() {
        let f = zin.by_index_raw(i)?;
        if f.name()? == "word/document.xml" {
            drop(f);
            out.start_file("word/document.xml", SimpleFileOptions::default())?;
            out.write_all(doc.as_bytes())?;
        } else {
            out.raw_copy_file(f)?;
        }
    }
    Ok(out.finish()?.into_inner())
}
