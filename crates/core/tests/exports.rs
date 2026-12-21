use finance_core::*;
use std::io::Read;

fn sample(n_extra: usize) -> Vec<Payment> {
    let sku = |v: &str, q, p: &str| Sku { specs: vec![Spec { name: "规格".into(), value: v.into() }], qty: q, unit_price: Some(p.parse().unwrap()), url: String::new() };
    let mut p = Payment::new("a".into(), Kind::Reimburse, "2026-12-17".parse().unwrap());
    p.seq = Some(34);
    p.owner_name = "Steven Zhang".into();
    p.owner_abbr = "STE".into();
    p.products = vec![
        Product { title: "螺母 <304> & 垫片".into(), url: "https://item.taobao.com/1".into(), skus: vec![sku("M2", 10, "0.35"), sku("M3", 20, "0.5")] },
        Product { title: "M2006 电机".into(), url: "https://item.taobao.com/2".into(), skus: vec![sku("P36", 1, "1199")] },
    ];
    p.delivery_fee = "8".parse().unwrap();
    p.category = Some("mech".into());
    p.adjustment = "-5".parse().unwrap();
    p.rate = Some("1.13".parse().unwrap());
    p.rate_source = RateSource::Fallback;
    p.rate_note = "未取得汇丰汇率".into();
    p.status = Status::Approved;
    p.submission = Some(Submission { department: Department::Ses, no: 3, at: "2026-12-21 10:00:00".into(), actor: "Lee".into() });
    let mut v = vec![p.clone()];
    for i in 0..n_extra {
        let mut q = p.clone();
        q.seq = Some(35 + i as i64);
        v.push(q);
    }
    v
}

#[test]
fn docx_and_xlsx() {
    let dir = std::env::var("EXPORT_OUT").ok();
    for (name, extra) in [("one", 0), ("many", 11)] {
        let ps = sample(extra);
        let docx = fo_docx::export(&ps).unwrap();
        let mut xml = String::new();
        zip::ZipArchive::new(std::io::Cursor::new(&docx)).unwrap().by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
        assert!(xml.contains(">34-delivery<") && xml.contains(">34-1.2<") && xml.contains("&lt;304&gt; &amp;"));
        // 每笔的第一行写完整编号，与凭证 PDF 的文件名一致，不能只写第几笔。
        for p in &ps { assert_eq!(xml.matches(&format!(">{}<", p.code().unwrap())).count(), 1); }
        assert!(!xml.contains(">1<"));
        assert_eq!(xml.matches("</w:tr>").count(), 3 + 34.max(ps.len() * 5));
        let xlsx = excel::export(&ps, &[Category { id: "mech".into(), name: "Mech 相关".into(), archived: true }]).unwrap();
        let mut strings = String::new();
        zip::ZipArchive::new(std::io::Cursor::new(&xlsx)).unwrap().by_name("xl/sharedStrings.xml").unwrap().read_to_string(&mut strings).unwrap();
        assert!(strings.contains("Mech 相关"), "停用的领域仍要显示名称");
        assert!(strings.contains("第几次提交") && strings.contains(">SES<") && strings.contains("已提交部门"));
        if let Some(d) = &dir {
            std::fs::write(format!("{d}/{name}.docx"), docx).unwrap();
            std::fs::write(format!("{d}/{name}.xlsx"), xlsx).unwrap();
        }
    }
    let mut p = sample(0);
    p[0].rate = None;
    assert!(fo_docx::export(&p).is_err());
}

/// 0.1.0 写出的申请（服务器回应和本机缓存都是这个格式）必须能被当前版本读取。
/// 新增字段一律带 #[serde(default)]，这个测试才会通过。
#[test]
fn reads_payments_written_by_0_1_0() {
    let p: finance_core::Payment = serde_json::from_str(include_str!("fixtures/payment-0.1.0.json")).unwrap();
    assert_eq!(p.products.len(), 2);
    assert_eq!(p.products[1].title, "第二件商品 【包邮】 全角符号～");
}

#[test]
fn version_comparison() {
    use finance_core::older_than;
    assert!(older_than("0.1.0", "0.2.0") && older_than("0.9.9", "0.10.0") && older_than("1.2", "1.2.1"));
    assert!(!older_than("0.2.0", "0.2.0") && !older_than("1.0.0", "0.9.0") && !older_than("0.1.0", "") && !older_than("dev", "0.2.0"));
}
