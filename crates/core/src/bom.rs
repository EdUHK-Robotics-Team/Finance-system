//! 嘉立创 EDA / 立创商城 / JLCPCB BOM 表解析（xlsx、xls、csv、tsv）。
use crate::{round2, Product, Sku, Spec};
use anyhow::{bail, ensure, Context, Result};
use calamine::{Data, Reader, Xls, Xlsx};
use rust_decimal::Decimal;
use std::{io::{Cursor, Read}, path::Path};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BomRow {
    pub part: String,
    pub footprint: String,
    pub brand: String,
    pub lcsc: String,
    pub designator: String,
    pub qty: u32,
    pub unit_price: Option<Decimal>,
}

#[derive(Debug)]
pub struct Bom {
    pub rows: Vec<BomRow>,
    /// 无法识别而跳过的行，必须展示给用户。
    pub warnings: Vec<Skipped>,
}

#[derive(Default)]
struct Cols { mpn: Option<usize>, comment: Option<usize>, name: Option<usize>, footprint: Option<usize>, brand: Option<usize>,
    lcsc: Option<usize>, designator: Option<usize>, qty: Option<usize>, price: Option<usize>, subtotal: Option<usize> }

fn norm(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == '#').collect()
}

fn detect(row: &[String]) -> Option<Cols> {
    let cells: Vec<String> = row.iter().map(|c| norm(c)).collect();
    // 每个字段按别名优先级匹配，先写的优先。
    let find = |names: &[&str]| names.iter().find_map(|n| cells.iter().position(|c| c == n));
    let prefix = |names: &[&str]| names.iter().find_map(|n| cells.iter().position(|c| c.starts_with(n)));
    let c = Cols {
        mpn: find(&["manufacturerpart", "manufacturerpartnumber", "mfrpart#", "mfrpart", "mpn", "厂家型号", "制造商型号", "制造商料号", "制造商编号", "型号"]),
        comment: find(&["comment", "value", "name", "注释", "值", "参数"]),
        name: find(&["商品名称", "品名", "元件名称", "名称", "description", "描述"]),
        footprint: find(&["footprint", "package", "封装", "封装规格", "商品封装"]),
        brand: find(&["manufacturer", "brand", "品牌", "制造商", "厂家", "厂商"]),
        lcsc: find(&["supplierpart", "lcscpart#", "lcscpart", "lcscpartnumber", "jlcpcbpart#", "jlcpcbpart", "lcsc", "lcsc#", "商品编号", "立创编号", "立创商城编号", "立创商品编号", "供应商编号", "供应商料号", "供应商型号"]),
        designator: find(&["designator", "reference", "references", "refdes", "位号"]),
        qty: find(&["quantity", "qty", "数量", "订购数量", "购买数量", "采购数量", "用量"]).or_else(|| prefix(&["订购数量", "购买数量", "采购数量", "数量", "qty", "quantity"])),
        price: find(&["单价", "商品单价", "unitprice", "price"]).or_else(|| prefix(&["单价", "商品单价", "unitprice"])),
        subtotal: find(&["小计", "商品金额", "金额", "extprice", "extendedprice", "subtotal"]).or_else(|| prefix(&["小计", "商品金额"])),
    };
    let ident = c.mpn.or(c.comment).or(c.name).or(c.lcsc).is_some();
    (ident && c.qty.or(c.designator).is_some()).then_some(c)
}

fn number(s: &str) -> Option<Decimal> {
    let t: String = s.chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-')).collect();
    t.parse().ok().filter(|d: &Decimal| *d >= Decimal::ZERO)
}

fn decode(bytes: &[u8]) -> String {
    if let Some((enc, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return enc.decode(bytes).0.into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.into(),
        Err(_) => encoding_rs::GB18030.decode(bytes).0.into_owned(),
    }
}

// 文件来自外部，先限制规模再解析。真实 BOM 远小于这些上限。
const MAX_FILE: usize = 10 << 20;
const MAX_UNPACKED: u64 = 100 << 20;
const MAX_ROWS: usize = 5000;
const MAX_COLS: usize = 200;
/// 与服务器对一笔申请的型号上限一致。
const MAX_PARTS: usize = 1000;

#[derive(Default)]
struct Grid(Vec<Vec<String>>);
impl Grid {
    /// 只为真正有内容的格子分配内存；表格声明的尺寸不可信。
    fn put(&mut self, row: usize, col: usize, v: String) -> Result<()> {
        if v.is_empty() || col >= MAX_COLS { return Ok(()); }
        ensure!(row < MAX_ROWS, "表格超过 {MAX_ROWS} 行，请只保留 BOM 内容后再导入");
        if self.0.len() <= row { self.0.resize(row + 1, vec![]); }
        let r = &mut self.0[row];
        if r.len() <= col { r.resize(col + 1, String::new()); }
        r[col] = v;
        Ok(())
    }
    fn is_bom(&self) -> bool { self.0.iter().take(30).any(|r| detect(r).is_some()) }
}

/// 实际解压一遍来计数，不相信压缩包自报的大小。
fn check_unpacked(bytes: &[u8]) -> Result<()> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).context("无法打开 Excel 文件")?;
    ensure!(z.len() <= 2000, "Excel 文件结构异常");
    let mut left = MAX_UNPACKED;
    for i in 0..z.len() {
        let mut f = z.by_index(i).context("无法打开 Excel 文件")?.take(left + 1);
        let n = std::io::copy(&mut f, &mut std::io::sink()).context("Excel 文件已损坏")?;
        ensure!(n <= left, "Excel 文件解压后过大");
        left -= n;
    }
    Ok(())
}

fn grid(name: &str, bytes: &[u8]) -> Result<Vec<Vec<String>>> {
    ensure!(bytes.len() <= MAX_FILE, "文件超过 10 MB，不像是 BOM");
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    // 嘉立创导出的“xls”有时实际是文本，按文件头而不是扩展名判断。
    let (xlsx, xls) = (bytes.starts_with(b"PK\x03\x04"), bytes.starts_with(b"\xD0\xCF\x11\xE0"));
    let mut first = None;
    if xlsx {
        check_unpacked(bytes)?;
        let mut wb: Xlsx<_> = calamine::open_workbook_from_rs(Cursor::new(bytes)).context("无法打开 Excel 文件")?;
        for sheet in wb.sheet_names() {
            // 图表页没有单元格。
            let Ok(mut cells) = wb.worksheet_cells_reader(&sheet) else { continue };
            let mut g = Grid::default();
            while let Some(c) = cells.next_cell().context("Excel 文件已损坏")? {
                let (r, col) = c.get_position();
                g.put(r as usize, col as usize, Data::from(c.get_value().clone()).to_string().trim().into())?;
            }
            if g.is_bom() { return Ok(g.0); }
            first.get_or_insert(g.0);
        }
        return first.context("Excel 文件里没有工作表");
    }
    if xls {
        let mut wb: Xls<_> = calamine::open_workbook_from_rs(Cursor::new(bytes)).context("无法打开 Excel 文件")?;
        for (_, range) in wb.worksheets() {
            let (r0, c0) = range.start().unwrap_or_default();
            let mut g = Grid::default();
            for (r, c, v) in range.used_cells() { g.put(r0 as usize + r, c0 as usize + c, v.to_string().trim().into())?; }
            if g.is_bom() { return Ok(g.0); }
            first.get_or_insert(g.0);
        }
        return first.context("Excel 文件里没有工作表");
    }
    if !matches!(ext.as_str(), "csv" | "tsv" | "txt" | "xls" | "xlsx") {
        bail!("不支持 .{ext} 文件，请选择 xlsx、xls 或 csv");
    }
    let text = decode(bytes);
    let head: String = text.lines().take(5).collect::<Vec<_>>().join("\n");
    let delim = b"\t,;".iter().copied().max_by_key(|d| head.bytes().filter(|b| b == d).count()).unwrap();
    let mut rd = csv::ReaderBuilder::new().delimiter(delim).has_headers(false).flexible(true).from_reader(text.as_bytes());
    let mut g = Grid::default();
    for (i, r) in rd.records().enumerate() {
        for (j, c) in r?.iter().enumerate() { g.put(i, j, c.trim().into())?; }
    }
    Ok(g.0)
}

/// 跳过的一行。元件名和数量是用户文件里的原文，与提示文字分开存放，界面转繁体时才不会改到它们。
#[derive(Clone, Debug, PartialEq)]
pub struct Skipped {
    pub line: usize,
    /// 数量无效时的（元件名，数量原文）；None 表示没有型号或商品编号。
    pub bad_qty: Option<(String, String)>,
}

impl std::fmt::Display for Skipped {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match &self.bad_qty {
            None => write!(f, "第 {} 行没有型号或商品编号，已跳过", self.line),
            Some((part, qty)) => write!(f, "第 {} 行（{part}）数量无效：“{qty}”，已跳过", self.line),
        }
    }
}

pub fn parse(file_name: &str, bytes: &[u8]) -> Result<Bom> {
    // 解析库遇到畸形文件时可能 panic，转成普通错误，不让整个程序退出。
    std::panic::catch_unwind(|| parse_inner(file_name, bytes)).unwrap_or_else(|_| bail!("无法识别这个文件，内容可能已损坏"))
}

fn parse_inner(file_name: &str, bytes: &[u8]) -> Result<Bom> {
    let g = grid(file_name, bytes)?;
    let (at, cols) = g.iter().take(30).enumerate().find_map(|(i, r)| detect(r).map(|c| (i, c)))
        .context("找不到 BOM 表头：需要有“型号/Comment/商品编号”以及“数量/Designator”列")?;
    let (mut rows, mut warnings) = (vec![], vec![]);
    for (i, r) in g.iter().enumerate().skip(at + 1) {
        let get = |c: Option<usize>| c.and_then(|c| r.get(c)).map(|s| s.trim().to_string()).unwrap_or_default();
        if r.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        let part = [cols.mpn, cols.comment, cols.name].into_iter().map(&get).find(|s| !s.is_empty()).unwrap_or_default();
        let lcsc = get(cols.lcsc);
        let designator = get(cols.designator);
        let line = i + 1;
        if part.is_empty() && lcsc.is_empty() {
            warnings.push(Skipped { line, bad_qty: None });
            continue;
        }
        let refs = designator.split([',', '，', ' ', ';']).filter(|s| !s.is_empty()).count() as u32;
        let qty_text = get(cols.qty);
        let qty = match number(&qty_text) {
            Some(d) if d.fract().is_zero() && d > Decimal::ZERO => d.to_string().split('.').next().unwrap().parse().unwrap_or(0),
            _ if refs > 0 && qty_text.is_empty() => refs,
            _ => 0,
        };
        if qty == 0 {
            warnings.push(Skipped { line, bad_qty: Some((if part.is_empty() { lcsc } else { part }, qty_text)) });
            continue;
        }
        let unit_price = number(&get(cols.price))
            .or_else(|| number(&get(cols.subtotal)).map(|s| (s / Decimal::from(qty)).round_dp(6)));
        ensure!(rows.len() < MAX_PARTS, "BOM 超过 {MAX_PARTS} 种元器件，请拆成多个文件");
        rows.push(BomRow { part, footprint: get(cols.footprint), brand: get(cols.brand), lcsc, designator, qty, unit_price });
    }
    if rows.is_empty() {
        bail!("BOM 里没有可导入的元器件");
    }
    Ok(Bom { rows, warnings })
}

/// 整张 BOM 作为一个商品导入，每个元器件是一个型号（34-1.1、34-1.2…）。
pub fn to_product(file_name: &str, bom: &Bom, boards: u32) -> Product {
    let skus = bom.rows.iter().map(|r| {
        let mut specs = vec![];
        for (n, v) in [("型号", &r.part), ("封装", &r.footprint), ("立创编号", &r.lcsc), ("品牌", &r.brand)] {
            if !v.is_empty() {
                specs.push(Spec { name: n.into(), value: v.clone() });
            }
        }
        while specs.len() < 3 {
            specs.push(Spec::default());
        }
        let key = if r.lcsc.is_empty() { &r.part } else { &r.lcsc };
        let qty = r.qty.saturating_mul(boards.max(1));
        let mut s = Sku { specs, qty, unit_price: None, url: format!("https://so.szlcsc.com/global.html?k={}", pct(key)) };
        s.set_paid(r.unit_price.map(|u| u * Decimal::from(qty)));
        s
    }).collect();
    let stem = Path::new(file_name).file_stem().and_then(|s| s.to_str()).unwrap_or("BOM");
    Product { title: format!("PCB 元器件 ({stem})"), url: String::new(), skus }
}

pub fn pct(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// 供界面显示：已有单价的小计。
pub fn priced_total(bom: &Bom) -> Decimal {
    bom.rows.iter().map(|r| round2(r.unit_price.unwrap_or_default() * Decimal::from(r.qty))).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jlceda_utf16_tsv() {
        let text = "No.\tQuantity\tComment\tDesignator\tFootprint\tValue\tManufacturer Part\tManufacturer\tSupplier Part\tSupplier\n\
            1\t2\t100nF\tC1,C2\tC0603\t100nF\tCC0603KRX7R9BB104\tYAGEO\tC14663\tLCSC\n\
            2\t\t10k\t\"R1,R2,R3\"\tR0603\t10k\t\t\t\t\n\t\t\t\t\t\t\t\t\t\n3\tabc\tX\t\t\t\t\t\t\t\n";
        let mut b = vec![0xFF, 0xFE];
        b.extend(text.encode_utf16().flat_map(|u| u.to_le_bytes()));
        let bom = parse("BOM_Board1.csv", &b).unwrap();
        assert_eq!(bom.rows.len(), 2);
        assert_eq!((bom.rows[0].part.as_str(), bom.rows[0].qty, bom.rows[0].lcsc.as_str()), ("CC0603KRX7R9BB104", 2, "C14663"));
        assert_eq!((bom.rows[1].part.as_str(), bom.rows[1].qty), ("10k", 3));
        assert_eq!(bom.warnings, [Skipped { line: 5, bad_qty: Some(("X".into(), "abc".into())) }]);
        let p = to_product("BOM_Board1.csv", &bom, 5);
        assert_eq!(p.skus[0].qty, 10);
        assert!(p.skus[0].url.ends_with("k=C14663"));
    }
    #[test]
    fn lcsc_order_gbk_with_prices() {
        let text = "立创商城订单\n序号,商品编号,品牌,厂家型号,封装,商品名称,订购数量（修改后）,商品单价(RMB),商品金额(RMB)\n1,C14663,YAGEO,CC0603,0603,电容,100,￥0.0231,2.31\n";
        let (b, _, _) = encoding_rs::GBK.encode(text);
        let bom = parse("order.csv", &b).unwrap();
        assert_eq!(bom.rows[0].qty, 100);
        assert_eq!(bom.rows[0].unit_price.unwrap().to_string(), "0.0231");
        assert_eq!(priced_total(&bom).to_string(), "2.31");
    }
    #[test]
    fn xlsx() {
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet();
        for (c, h) in ["Comment", "Designator", "Footprint", "JLCPCB Part #", "Qty"].iter().enumerate() { ws.write(0, c as u16, *h).unwrap(); }
        ws.write(1, 0, "ESP32").unwrap(); ws.write(1, 3, "C82899").unwrap(); ws.write(1, 4, 3).unwrap();
        let bom = parse("b.xlsx", &wb.save_to_buffer().unwrap()).unwrap();
        assert_eq!((bom.rows[0].qty, bom.rows[0].lcsc.as_str()), (3, "C82899"));
        assert!(parse("b.csv", b"a,b\n1,2\n").is_err());
    }

    fn raw_xlsx(sheet: &str) -> Vec<u8> {
        use std::io::Write;
        let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
        let pkg = "http://schemas.openxmlformats.org/package/2006";
        let doc = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        for (n, t) in [
            ("[Content_Types].xml", format!("<Types xmlns=\"{pkg}/content-types\"/>")),
            ("_rels/.rels", format!("<Relationships xmlns=\"{pkg}/relationships\"><Relationship Id=\"rId1\" Type=\"{doc}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>")),
            ("xl/workbook.xml", format!("<workbook xmlns=\"{main}\" xmlns:r=\"{doc}\"><sheets><sheet name=\"S\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>")),
            ("xl/_rels/workbook.xml.rels", format!("<Relationships xmlns=\"{pkg}/relationships\"><Relationship Id=\"rId1\" Type=\"{doc}/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>")),
            ("xl/worksheets/sheet1.xml", format!("<worksheet xmlns=\"{main}\"><sheetData>{sheet}</sheetData></worksheet>")),
        ] {
            z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(t.as_bytes()).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    #[test]
    fn hostile_files_are_refused_not_fatal() {
        let cell = |r: &str, v: &str| format!("<c r=\"{r}\" t=\"str\"><v>{v}</v></c>");
        let head = format!("<row r=\"1\">{}{}</row>", cell("A1", "型号"), cell("B1", "数量"));
        let ok = format!("{head}<row r=\"2\">{}{}</row>", cell("A2", "CC0603"), cell("B2", "5"));
        assert_eq!(parse("a.xlsx", &raw_xlsx(&ok)).unwrap().rows[0].qty, 5);
        // 两个相距极远的格子曾让程序申请 512 GB 内存。
        let far = format!("{ok}<row r=\"1048576\">{}</row>", cell("XFD1048576", "1"));
        assert_eq!(parse("a.xlsx", &raw_xlsx(&far)).unwrap().rows.len(), 1);
        let deep = format!("{ok}<row r=\"1048576\">{}</row>", cell("A1048576", "1"));
        assert!(parse("a.xlsx", &raw_xlsx(&deep)).unwrap_err().to_string().contains("行"));
        // 压缩炸弹：很小的文件解压出 120 MB。
        let bomb = raw_xlsx(&" ".repeat(120 << 20));
        assert!(bomb.len() < 1 << 20);
        assert!(parse("a.xlsx", &bomb).unwrap_err().to_string().contains("过大"));
        assert!(parse("a.csv", &vec![b'a'; MAX_FILE + 1]).is_err());
        let many: String = std::iter::once("型号,数量\n".to_string()).chain((0..1001).map(|i| format!("R{i},1\n"))).collect();
        assert!(parse("a.csv", many.as_bytes()).unwrap_err().to_string().contains("拆成"));
        // 截断和随机损坏的文件只能报错。
        let good = raw_xlsx(&ok);
        for n in (0..good.len()).step_by(7) {
            let _ = parse("a.xlsx", &good[..n]);
            let mut b = good.clone();
            b[n] ^= 0xFF;
            let _ = parse("a.xlsx", &b);
        }
        for n in 8..600 {
            let mut b = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1".to_vec();
            b.extend((0..n * 8).map(|i| (i * 31 % 251) as u8));
            let _ = parse("a.xls", &b);
        }
    }
}
