//! 单笔申请：填写、凭证、审核。
use crate::{lang::{self, t, tr, tr_record, Show}, net::Cmd, theme::*, tour::spot, ui::{today, App, BomImport}};
use eframe::egui::{self, *};
use finance_core::*;
use rust_decimal::Decimal;

/// 数字输入框：输入过程中保留原文，只有合法时才写回。
fn decimal(ui: &mut Ui, id: Id, v: &mut Option<Decimal>, hint: &str, width: f32) -> bool {
    let shown = v.map(|d| d.normalize().to_string()).unwrap_or_default();
    let parse = |s: &str| -> Result<Option<Decimal>, ()> { let s = s.trim().replace(',', ""); if s.is_empty() { Ok(None) } else { s.parse().map(Some).map_err(|_| ()) } };
    let mut text = ui.data(|d| d.get_temp::<String>(id)).filter(|t| parse(t) == Ok(*v) || parse(t).is_err()).unwrap_or(shown);
    let bad = parse(&text).is_err();
    let r = ui.add(field(&mut text).hint_text(hint).desired_width(width).horizontal_align(Align::Max).text_color(if bad { pal().red } else { pal().ink }));
    let mut changed = false;
    if r.changed() { if let Ok(n) = parse(&text) { changed = n != *v; *v = n; } }
    ui.data_mut(|d| d.insert_temp(id, text));
    changed
}

fn label(ui: &mut Ui, s: &str) {
    ui.allocate_ui_with_layout(vec2(66.0, 32.0), Layout::left_to_right(Align::Center), |ui| { ui.set_min_width(66.0); ui.label(muted(s)); });
}
fn field(text: &mut String) -> TextEdit<'_> { TextEdit::singleline(text).margin(vec2(9.0, 7.0)) }

impl App {
    pub fn detail(&mut self, ui: &mut Ui) {
        let Some(mut p) = self.edit.take() else { return };
        let mine = p.owner_id == self.my_id() || (p.version == 0 && p.seq.is_none());
        let editable = mine && p.status.owner_can_edit();
        let before = p.clone();
        let rate = self.rate_for(&p);
        let mut leave = false;
        // 放在 before 之后，旧草稿里的运费和过期的日期更正后才会保存。
        if editable && p.before_purchase() { p.date_purchase(today()); p.tidy(); }

        ui.horizontal(|ui| {
            if ui.button(with(icon::ARROW_LEFT, t!("返回"))).clicked() { leave = true; }
            ui.label(strong(p.code().unwrap_or_else(|| t!("新{}", p.kind.show())), 22.0));
            status_chip(ui, p.stage(), &p.stage().show());
            if !mine { ui.label(muted(format!("{} · {}", p.owner_name, p.kind.show()))); }
        });
        ui.add_space(4.0);
        let side = 306.0;
        let h = ui.available_height();
        ui.horizontal_top(|ui| {
            let left = ui.available_width() - side - 14.0;
            ui.allocate_ui_with_layout(vec2(left, h), Layout::top_down(Align::Min), |ui| {
                ScrollArea::vertical().id_salt("form").auto_shrink(false).show(ui, |ui| {
                    ui.set_max_width(left - 8.0);
                    if matches!(p.status, Status::Returned | Status::Rejected) {
                        if let Some(e) = p.events.last() { notice(ui, &format!("{}：{}", e.actor, tr_record(&e.text)), pal().amber, pal().amber_soft); }
                    }
                    if editable { self.form(ui, &mut p, &rate); } else { self.readonly(ui, &p); }
                    // 旧版本留下的图片仍要看得到、删得掉。
                    if !p.before_purchase() || !p.evidence.is_empty() || self.pending.iter().any(|x| x.1 == p.id) {
                        spot(ui, "evidence", |ui| self.evidence_card(ui, &p, editable));
                    }
                });
            });
            ui.add_space(6.0);
            ui.allocate_ui_with_layout(vec2(side, h), Layout::top_down(Align::Min), |ui| {
                ScrollArea::vertical().id_salt("side").auto_shrink(false).show(ui, |ui| spot(ui, "submit", |ui| self.summary(ui, &p, &rate, mine, editable)));
            });
        });

        let mut check = before.clone();
        check.copy_editable_from(&p);
        let changed = check != before;
        // 动作可能已经让这笔申请关闭（例如删除）。
        if matches!(self.page, crate::ui::Page::Detail(_)) {
            self.edit = Some(p);
            if changed { self.save_edit(); }
            if leave { self.edit = None; self.page = self.back.clone(); }
        }
        self.bom_dialog(ui.ctx());
    }

    fn form(&mut self, ui: &mut Ui, p: &mut Payment, rate: &Option<RateInfo>) {
        let before = p.before_purchase();
        if p.kind == Kind::Purchase && !before {
            notice(ui, t!("采购已批准。付款后请填写实际的付款方式、交易日期、实付金额、运费和优惠，再上传凭证。"), pal().amber, pal().amber_soft);
        }
        // 一笔申请就是一次付款，先说明这次付款是什么，再填细节。
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                heading(ui, icon::NOTE_PENCIL, t!("这次付款的备注"));
                ui.label(muted(t!("一笔申请对应一次付款")));
            });
            ui.add(TextEdit::multiline(&mut p.note).hint_text(t!("推荐填写：买了什么、用在哪里")).margin(vec2(9.0, 7.0)).desired_rows(2).desired_width(f32::INFINITY));
        });
        card(ui, |ui| {
            if before { heading(ui, icon::SHOPPING_CART, t!("采购信息")); } else { heading(ui, icon::CREDIT_CARD, t!("交易信息")); }
            // 停用的领域不再供选择；已选中的仍显示，以免看起来没有选。
            let cats: Vec<&Category> = self.categories.iter().filter(|c| !c.archived || p.category.as_deref() == Some(&c.id)).collect();
            if !cats.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    label(ui, t!("报销领域"));
                    for c in cats { ui.selectable_value(&mut p.category, Some(c.id.clone()), &c.name); }
                });
            }
            ui.horizontal_wrapped(|ui| {
                label(ui, t!("购买平台"));
                for x in Platform::ALL { ui.selectable_value(&mut p.platform, *x, x.show()); }
                if p.platform == Platform::Other { ui.add(field(&mut p.platform_other).hint_text(t!("请注明平台名称")).desired_width(170.0)); }
            });
            if !before { ui.horizontal_wrapped(|ui| {
                label(ui, t!("付款方式"));
                for x in PayMethod::ALL { ui.selectable_value(&mut p.pay_method, *x, x.show()); }
                if p.pay_method == PayMethod::Card && ui.add(field(&mut p.card_no).hint_text(t!("卡号后四位")).desired_width(190.0)).changed() { p.card_no = last4(&p.card_no); }
            }); }
            ui.horizontal_wrapped(|ui| {
                if before { label(ui, t!("币种")); } else {
                    label(ui, t!("交易日期"));
                    ui.add(egui_extras::DatePickerButton::new(&mut p.txn_date).id_salt("txn").format("%Y-%m-%d").show_icon(false).highlight_weekends(false));
                    ui.add_space(10.0);
                    ui.label(muted(t!("币种")));
                }
                ComboBox::from_id_salt("ccy").selected_text(p.currency.show()).show_ui(ui, |ui| for c in Currency::ALL { ui.selectable_value(&mut p.currency, *c, c.show()); });
            });
        });

        // 取得编号前只显示分项部分：1、1.1、delivery
        let n = p.seq.map(|s| format!("{s}-")).unwrap_or_default();
        let many = p.products.len() > 1;
        let mut remove = None;
        for (i, pr) in p.products.iter_mut().enumerate() {
            spot(ui, if i == 0 { "product" } else { "" }, |ui| card(ui, |ui| {
                ui.horizontal(|ui| {
                    heading(ui, icon::PACKAGE, &t!("商品 {n}{}", i + 1));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| if many && ui.small_button(with(icon::TRASH, t!("移除商品"))).clicked() { remove = Some(i); });
                });
                ui.horizontal(|ui| { label(ui, "Title"); ui.add(field(&mut pr.title).hint_text(t!("商品页上的完整标题，逐字照抄")).desired_width(f32::INFINITY)); });
                ui.horizontal(|ui| {
                    label(ui, t!("购买链接"));
                    let auto = pr.url.is_empty() && pr.skus.iter().all(|s| !s.url.is_empty());
                    let r = ui.add(field(&mut pr.url).hint_text(if auto { t!("每个元器件已有立创商城链接") } else { t!("推荐填写：粘贴链接或整段分享口令；已下架可留空") }).desired_width(f32::INFINITY));
                    if r.changed() && !is_url(&pr.url) { if let Some(u) = extract_url(&pr.url) { pr.url = u; } }
                });
                ui.add_space(4.0);
                let single = pr.skus.len() == 1;
                let mut drop_sku = None;
                for (j, s) in pr.skus.iter_mut().enumerate() {
                    let id = Id::new((&p.id, i, j));
                    ui.push_id(id, |ui| {
                        Frame::new().fill(pal().bg).corner_radius(10).inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.add_sized([50.0, 32.0], Label::new(muted(if single { format!("{n}{}", i + 1) } else { format!("{n}{}.{}", i + 1, j + 1) })));
                                for (k, sp) in s.specs.iter_mut().enumerate() {
                                    let hint = if !sp.name.is_empty() { sp.name.clone() } else { match k { 0 => t!("选型 1，如 M3").into(), 1 => t!("选型 2，如 10mm").into(), 2 => t!("选型 3，如 平头").into(), k => t!("选型 {}", k + 1) } };
                                    let w = ui.fonts(|f| f.layout_no_wrap(sp.value.clone(), FontId::proportional(14.0), pal().ink).size().x + 16.0).clamp(112.0, 260.0);
                                    ui.add(field(&mut sp.value).hint_text(hint).desired_width(w)).on_hover_text(if sp.name.is_empty() { t!("选型 {}", k + 1) } else { sp.name.clone() });
                                }
                                if s.specs.len() < 30 && ui.button(with(icon::PLUS, t!("选型"))).clicked() { s.specs.push(Spec::default()); }
                            });
                            // 窄窗口放不下时换行，不能撑宽左栏。
                            ui.horizontal_wrapped(|ui| {
                                if ui.available_width() > 420.0 { ui.add_space(58.0); }
                                ui.label(muted(t!("数量")));
                                let mut qty = s.qty;
                                if ui.add(DragValue::new(&mut qty).range(1..=1_000_000).speed(0.1)).changed() { s.set_qty(qty); }
                                let ccy = p.currency.display_code();
                                ui.label(muted(if before { t!("预计 {ccy}") } else { t!("实付 {ccy}") }));
                                let mut paid = s.paid();
                                if decimal(ui, id.with("paid"), &mut paid, "0.00", 90.0) { s.set_paid(paid); }
                                if !single && ui.small_button(with(icon::TRASH, t!("移除"))).clicked() { drop_sku = Some(j); }
                            });
                        });
                    });
                }
                if let Some(j) = drop_sku { pr.skus.remove(j); }
                if ui.button(with(icon::PLUS, t!("同一链接下的另一个型号"))).clicked() { pr.skus.push(Sku::default()); }
            }));
        }
        if let Some(i) = remove { p.products.remove(i); }
        ui.horizontal(|ui| {
            if ui.button(with(icon::PLUS, t!("添加商品"))).clicked() { p.products.push(Product::default()); }
            if ui.button(with(icon::FILE_ARROW_UP, t!("导入嘉立创 BOM"))).clicked() {
                if let Some(f) = rfd::FileDialog::new().add_filter("BOM", &["xlsx", "xls", "csv", "tsv", "txt"]).pick_file() {
                    let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    match std::fs::read(&f).map_err(Into::into).and_then(|b| bom::parse(&name, &b)) {
                        Ok(bom) => self.bom = Some(BomImport { file: name, bom, boards: 1 }),
                        Err(e) => self.toast(format!("{name}：{}", tr(&format!("{e:#}"))), true),
                    }
                }
            }
        });

        if !before { card(ui, |ui| {
            heading(ui, icon::TRUCK, t!("运费与优惠"));
            ui.horizontal_wrapped(|ui| {
                label(ui, t!("运费"));
                let mut v = (!p.delivery_fee.is_zero()).then_some(p.delivery_fee);
                if decimal(ui, Id::new((&p.id, "fee")), &mut v, "0.00", 90.0) { p.delivery_fee = v.unwrap_or_default(); }
                ui.label(muted(t!("单独列为 {n}delivery")));
                ui.add_space(12.0);
                ui.label(muted(t!("优惠 / 调整")));
                let mut v = (!p.adjustment.is_zero()).then_some(p.adjustment);
                if decimal(ui, Id::new((&p.id, "adj")), &mut v, t!("减免填 -5"), 90.0) { p.adjustment = v.unwrap_or_default(); }
            });
            ui.label(muted(t!("平台已经减掉的价格直接算进各型号的实付；付款时另外用了券，才填优惠。")));
        }); }
        if rate.as_ref().is_some_and(|r| r.rate.is_none()) { notice(ui, &tr(&rate.as_ref().unwrap().note), pal().red, pal().red_soft); }
    }

    fn readonly(&mut self, ui: &mut Ui, p: &Payment) {
        card(ui, |ui| {
            if !p.note.is_empty() { ui.horizontal_wrapped(|ui| { ui.label(muted(t!("备注"))); ui.label(&p.note); }); }
            ui.horizontal_wrapped(|ui| {
                let mut rows = vec![(t!("平台"), lang::platform(p))];
                if !p.before_purchase() { rows.extend([(t!("交易日期"), p.txn_date.to_string()), (t!("付款方式"), lang::pay(p))]); }
                if let Some(s) = &p.submission { rows.push((t!("提交部门"), format!("{} · {}", tr(&s.label()), s.at.get(..10).unwrap_or(&s.at)))); }
                rows.push((t!("申请人"), format!("{} ({})", p.owner_name, p.owner_abbr)));
                for (k, v) in rows {
                    ui.label(muted(k));
                    ui.label(v);
                    ui.add_space(14.0);
                }
            });
            if self.categories.is_empty() { return; }
            ui.horizontal(|ui| {
                ui.label(muted(t!("报销领域")));
                let now = category_name(&self.categories, p.category.as_deref()).unwrap_or(t!("未分类")).to_string();
                // 只影响统计，所以已报销的也可以由财务更正。
                if !self.is_finance() || p.status == Status::Draft { ui.label(now); return; }
                let mut pick = p.category.clone();
                ComboBox::from_id_salt("category").width(220.0).selected_text(now).show_ui(ui, |ui| {
                    for c in self.categories.iter().filter(|c| !c.archived) { ui.selectable_value(&mut pick, Some(c.id.clone()), &c.name); }
                });
                if let Some(category) = pick.filter(|c| Some(c) != p.category.as_ref()) { self.send(Cmd::SetCategory { id: p.id.clone(), category, version: p.version }); }
            });
        });
        card(ui, |ui| {
            ScrollArea::horizontal().id_salt("lines").show(ui, |ui| {
                Grid::new("lines").num_columns(5).spacing(vec2(16.0, 10.0)).striped(true).show(ui, |ui| {
                    for h in [t!("编号"), t!("内容"), t!("数量"), p.currency.display_code(), "HK$"] { ui.label(muted(h)); }
                    ui.end_row();
                    for l in p.lines(p.rate) {
                        ui.label(strong(&l.code, 13.5));
                        ui.vertical(|ui| {
                            ui.set_max_width(300.0);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            if is_url(&l.url) { ui.hyperlink_to(&l.title, &l.url); } else { ui.label(&l.title); }
                            if !l.spec.is_empty() { ui.label(muted(&l.spec)); }
                        });
                        ui.label(l.qty.map(|q| q.to_string()).unwrap_or_default());
                        ui.label(money(l.amount));
                        ui.label(l.hkd.map(money).unwrap_or_default());
                        ui.end_row();
                    }
                });
            });
        });
    }

    fn evidence_card(&mut self, ui: &mut Ui, p: &Payment, editable: bool) {
        card(ui, |ui| {
            // 说明较长，不换行会把左栏撑宽，小窗口下右侧的提交按钮就被挤出去。
            ui.horizontal_wrapped(|ui| {
                heading(ui, icon::IMAGES, t!("凭证"));
                ui.label(muted(t!("三类各至少一张，齐全后才能进入最终审核。上传时自动压缩并移除照片定位信息。")));
            });
            ui.columns(3, |cols| for (ui, k) in cols.iter_mut().zip(EvidenceKind::ALL) {
                let mut items: Vec<(String, Option<&EvidenceMeta>)> = p.evidence.iter().filter(|e| e.kind == *k).map(|e| (e.id.clone(), Some(e))).collect();
                items.extend(self.pending.iter().filter(|x| x.1 == p.id && x.2 == *k).map(|x| (x.0.clone(), None)));
                Frame::new().fill(pal().bg).stroke(Stroke::new(1.0_f32, if items.is_empty() { pal().line } else { pal().mint })).corner_radius(10).inner_margin(10).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(170.0);
                    ui.label(strong(with(evidence_icon(*k), k.show()), 13.5));
                    for (id, uploaded) in &items {
                        self.thumb(ui, id, *uploaded);
                        ui.horizontal(|ui| {
                            if uploaded.is_none() { ui.label(muted(t!("待上传"))); }
                            if editable && ui.small_button(with(icon::TRASH, t!("移除"))).clicked() { self.send(Cmd::DeleteEvidence(id.clone())); }
                        });
                    }
                    if items.is_empty() { ui.label(muted(t!("未上传"))); }
                    if editable && !p.before_purchase() && items.len() < 6 && ui.button(if items.is_empty() { with(icon::UPLOAD_SIMPLE, t!("选择图片")) } else { with(icon::PLUS, t!("再加一张")) }).clicked() {
                        if let Some(files) = rfd::FileDialog::new().add_filter(t!("图片"), &["jpg", "jpeg", "png", "webp", "bmp"]).pick_files() {
                            self.send(Cmd::AddEvidence { payment: p.id.clone(), kind: *k, files });
                        }
                    }
                });
            });
        });
    }

    /// 打开之后内容又变了（汇率更正、撤回重交、换了凭证），必须重新看过才能继续。
    fn unchanged_since_opened(&mut self, ui: &mut Ui, p: &Payment) -> bool {
        let now = p.seen();
        if self.reviewed.as_ref().is_none_or(|r| r.0 != p.id) { self.reviewed = Some((p.id.clone(), now)); return true; }
        if self.reviewed.as_ref().is_some_and(|r| r.1 == now) { return true; }
        notice(ui, t!("你打开之后，这笔申请的内容有更新。请重新核对金额、明细和凭证。"), pal().amber, pal().amber_soft);
        if ui.button(with(icon::CHECK, t!("我已重新核对"))).clicked() { self.reviewed = Some((p.id.clone(), now)); }
        false
    }

    /// 已上传的图片按内容识别，编号相同但换过图的会重新下载。
    fn thumb(&mut self, ui: &mut Ui, id: &str, uploaded: Option<&EvidenceMeta>) {
        let id = uploaded.map_or(id, |e| &e.sha256);
        if !self.textures.contains_key(id) && !self.fetching.contains(id) && !self.broken.contains(id) {
            let b = self.store.lock().unwrap().blob(id);
            match b {
                Some(b) => if let Some(t) = texture(ui.ctx(), id, &b, 480) { self.textures.insert(id.into(), t); } else { self.broken.insert(id.into()); },
                None => if let Some(e) = uploaded { self.fetching.insert(id.into()); self.send(Cmd::FetchEvidence(e.clone())); },
            }
        }
        match self.textures.get(id) {
            Some(t) => {
                let r = ui.add(Image::new(t).max_size(vec2(ui.available_width(), 120.0)).corner_radius(6).sense(Sense::click())).on_hover_cursor(CursorIcon::ZoomIn);
                if r.clicked() { self.viewer = Some(id.into()); }
            }
            None if self.broken.contains(id) => { ui.label(RichText::new(t!("图片打不开，请重新上传")).size(12.5).color(pal().red)); }
            None => { ui.spinner(); }
        }
    }

    /// 只提醒，不阻止：两次金额相同的购买是正常的。
    fn similar_notice(&self, ui: &mut Ui, p: &Payment, mine: bool) {
        let waiting: Vec<_> = self.pending.iter().filter(|x| x.2 == EvidenceKind::Payment).map(|x| (x.1.clone(), x.3.clone())).collect();
        // 审核别人的申请时，不和自己没提交的草稿比较。
        let hits: Vec<_> = self.list.iter().map(|x| &x.0).filter(|o| mine || o.status != Status::Draft)
            .filter_map(|o| p.similar(o, &waiting).map(|why| format!("· {}\n  {}", o.code().unwrap_or_else(|| lang::title(o)), tr(why)))).collect();
        if hits.is_empty() { return; }
        let mut text = format!("{}\n{}", t!("可能与以下申请重复，请先核对。确实是另一笔就可以继续。"), hits[..hits.len().min(4)].join("\n"));
        if hits.len() > 4 { text += &format!("\n{}", t!("…以及另外 {} 笔", hits.len() - 4)); }
        notice(ui, &text, pal().amber, pal().amber_soft);
    }

    fn summary(&mut self, ui: &mut Ui, p: &Payment, rate: &Option<RateInfo>, mine: bool, editable: bool) {
        let value = rate.as_ref().and_then(|r| r.rate);
        card(ui, |ui| {
            ui.label(muted(if p.before_purchase() { t!("预计合计") } else { t!("付款合计（应与付款截图一致）") }));
            ui.label(strong(format!("{} {}", p.currency.display_code(), money(p.total())), 20.0));
            match (value, rate) {
                (Some(v), Some(r)) => {
                    if r.source != RateSource::Hkd {
                        ui.label(strong(format!("HK$ {}", money(p.total_hkd(Some(v)).unwrap_or_default())), 26.0).color(pal().mint));
                        let lead = if p.rate.is_some() { t!("已锁定汇率") } else { t!("预估汇率") };
                        if r.source == RateSource::Fallback { notice(ui, &format!("{lead} {}。{}", v.normalize(), tr_record(&r.note)), pal().amber, pal().amber_soft); }
                        else { ui.label(muted(format!("{lead} {} · {}", v.normalize(), tr_record(&r.note)))); }
                    }
                }
                _ => { ui.label(muted(t!("港币金额在提交时由服务器按当日汇率锁定"))); }
            }
            if let (Some(a), Some(now)) = (p.approved_hkd, p.total_hkd(value)) {
                let over = now > a;
                ui.label(RichText::new(t!("采购批准金额 HK$ {}{}", money(a), if over { t!("，现超出 {}", money(now - a)) } else { String::new() })).size(12.5).color(if over { pal().red } else { pal().muted }));
            }
        });

        // 没有任何可做的操作时不画，免得留一张空白卡片。
        let acts = editable || !p.evidence.is_empty() || matches!(p.status, Status::Submitted | Status::FinalReview)
            || (self.is_finance() && (p.status == Status::Approved || (!mine && p.status == Status::AwaitingEvidence)));
        if acts { card(ui, |ui| {
            ui.spacing_mut().button_padding.x = 14.0;
            if editable || (self.is_finance() && matches!(p.status, Status::Submitted | Status::AwaitingEvidence | Status::FinalReview | Status::Approved)) { self.similar_notice(ui, p, mine); }
            if editable {
                let mut problems = p.problems(today());
                problems.extend(p.duplicate_evidence());
                let has = |k: EvidenceKind| p.evidence.iter().any(|e| e.kind == k) || self.pending.iter().any(|x| x.1 == p.id && x.2 == k);
                let missing: Vec<_> = EvidenceKind::ALL.iter().filter(|k| !has(**k)).map(|k| k.show()).collect();
                let buying = p.before_purchase();
                let text = if buying { t!("提交采购申请") } else if missing.is_empty() { t!("提交最终审核") } else { t!("提交报销") };
                let blocked = !buying && p.status == Status::AwaitingEvidence && !missing.is_empty();
                if ui.add_enabled_ui(problems.is_empty() && !blocked, |ui| primary(ui, &with(action_icon(Action::Submit), text))).inner.clicked() {
                    self.send(Cmd::Action { id: p.id.clone(), action: Action::Submit, note: String::new(), seen: None });
                }
                if !problems.is_empty() {
                    ui.label(muted(t!("提交前还需要：")));
                    for x in problems.iter().take(8) { ui.label(RichText::new(format!("· {}", tr(x))).size(12.5).color(pal().amber)); }
                    if problems.len() > 8 { ui.label(muted(t!("…以及另外 {} 项", problems.len() - 8))); }
                }
                for x in p.suggestions().iter().take(4) { ui.label(muted(format!("· {}", tr(x)))); }
                if !buying && !missing.is_empty() { ui.label(muted(format!("{}：{}", if blocked { t!("还缺少凭证") } else { t!("可以先提交取得编号，之后再补凭证") }, missing.join("、")))); }
                if p.status == Status::Draft && p.seq.is_none() {
                    if !self.confirm_delete { if ui.small_button(with(icon::TRASH, t!("删除草稿"))).clicked() { self.confirm_delete = true; } }
                    else { ui.horizontal(|ui| {
                        if danger(ui, &with(icon::TRASH, t!("确认删除"))).clicked() { self.send(Cmd::Delete(p.id.clone())); }
                        if ui.button(t!("取消")).clicked() { self.confirm_delete = false; }
                    }); }
                }
            } else if mine && matches!(p.status, Status::Submitted | Status::FinalReview) {
                ui.label(muted(if self.is_finance() { t!("这是你自己的申请，可以直接审核，也可以撤回修改。") } else { t!("财务正在处理。需要更改时可先撤回。") }));
                if ui.button(with(action_icon(Action::Withdraw), t!("撤回修改"))).clicked() { self.send(Cmd::Action { id: p.id.clone(), action: Action::Withdraw, note: String::new(), seen: None }); }
            }
            if self.is_finance() && p.status != Status::Draft {
                let reviewing = matches!(p.status, Status::Submitted | Status::FinalReview);
                let can_return = reviewing || p.status == Status::Approved;
                let unchanged = self.unchanged_since_opened(ui, p);
                // 终审要看过全部凭证；有一张没显示出来就不能通过。
                let shown = p.status != Status::FinalReview || p.evidence.iter().all(|e| self.textures.contains_key(&e.sha256));
                if reviewing && !shown { ui.label(RichText::new(t!("凭证图片全部显示后才能通过。")).size(12.5).color(pal().amber)); }
                if reviewing && ui.add_enabled_ui(unchanged && shown, |ui| primary(ui, &with(action_icon(Action::Approve), if p.status == Status::Submitted { t!("批准采购") } else { t!("审核通过") }))).inner.clicked() {
                    self.send(Cmd::Action { id: p.id.clone(), action: Action::Approve, note: self.note.clone(), seen: Some((p.version, p.seen())) });
                    self.note.clear();
                }
                if can_return || (!mine && p.status == Status::AwaitingEvidence) {
                    ui.add(TextEdit::multiline(&mut self.note).hint_text(t!("退回或拒绝时必须写明原因")).desired_rows(2).desired_width(f32::INFINITY));
                    ui.add_enabled_ui(!self.note.trim().is_empty(), |ui| ui.horizontal(|ui| {
                        for (a, show) in [(Action::Return, can_return), (Action::Reject, p.status != Status::Approved)] {
                            let hit = show && if a == Action::Reject { danger(ui, &with(action_icon(a), a.show())) } else { ui.button(with(action_icon(a), a.show())) }.clicked();
                            if hit { self.send(Cmd::Action { id: p.id.clone(), action: a, note: self.note.clone(), seen: Some((p.version, p.seen())) }); self.note.clear(); }
                        }
                    }));
                }
            }
            // 放在下方，避免连续点击“审核通过”时误触。
            if self.is_finance() && p.status == Status::Approved && ui.button(with(icon::BUILDINGS, if p.submission.is_some() { t!("重新提交…") } else { t!("提交给部门…") })).clicked() { self.ask_send(std::slice::from_ref(p)); }
            if self.is_finance() && p.stage() == Status::Sent && ui.button(with(action_icon(Action::MarkPaid), t!("标记为已报销…"))).clicked() { self.ask_paid(std::slice::from_ref(p)); }
            if !p.evidence.is_empty() && ui.button(with(icon::FILE_PDF, t!("导出凭证 PDF"))).clicked() {
                let name = format!("{}.pdf", p.code().unwrap_or_else(|| "evidence".into()));
                if let Some(to) = rfd::FileDialog::new().set_file_name(name).add_filter("PDF", &["pdf"]).save_file() { self.send(Cmd::Pdf { id: p.id.clone(), to }); }
            }
        }); }

        if !p.events.is_empty() {
            card(ui, |ui| {
                heading(ui, icon::CLOCK_COUNTER_CLOCKWISE, t!("记录"));
                for e in p.events.iter().rev() {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(RichText::new(tr_record(&e.text)).size(13.0));
                    ui.label(muted(format!("{} · {}", if e.actor == "系统" { tr(&e.actor) } else { e.actor.clone() }, e.at.get(..16).unwrap_or(&e.at))));
                    ui.add_space(6.0);
                }
            });
        }
    }

    fn bom_dialog(&mut self, ctx: &Context) {
        let Some(mut b) = self.bom.take() else { return };
        let (mut ok, mut cancel) = (false, false);
        Modal::new("bom".into()).frame(dialog()).show(ctx, |ui| {
            ui.set_width(620.0);
            ui.label(strong(t!("导入 BOM"), 18.0));
            ui.label(muted(t!("{} · 识别到 {} 种元器件", b.file, b.bom.rows.len())));
            ui.horizontal(|ui| { ui.label(t!("数量乘以")); ui.add(DragValue::new(&mut b.boards).range(1..=1000)); ui.label(t!("套")); });
            let unpriced = b.bom.rows.iter().filter(|r| r.unit_price.is_none()).count();
            if unpriced > 0 { notice(ui, &t!("{unpriced} 种元器件在 BOM 中没有单价，导入后需要补填实付金额。立创商城的订单导出表带有单价，会自动算好。"), pal().amber, pal().amber_soft); }
            for w in b.bom.warnings.iter().take(6) { ui.label(RichText::new(lang::skipped(w)).size(12.5).color(pal().amber)); }
            if b.bom.warnings.len() > 6 { ui.label(muted(t!("…另有 {} 行被跳过", b.bom.warnings.len() - 6))); }
            ScrollArea::both().max_height(300.0).show(ui, |ui| Grid::new("bomgrid").striped(true).spacing(vec2(16.0, 6.0)).show(ui, |ui| {
                for h in [t!("型号"), t!("封装"), t!("立创编号"), t!("位号"), t!("数量"), t!("金额")] { ui.label(muted(h)); }
                ui.end_row();
                for r in &b.bom.rows {
                    for t in [&r.part, &r.footprint, &r.lcsc] { ui.label(t); }
                    ui.add_sized([110.0, 18.0], Label::new(&r.designator).truncate());
                    ui.label((r.qty.saturating_mul(b.boards)).to_string());
                    ui.label(r.unit_price.map(|d| money(d * Decimal::from(r.qty.saturating_mul(b.boards)))).unwrap_or("—".into()));
                    ui.end_row();
                }
            }));
            ui.horizontal(|ui| { ok = primary(ui, t!("导入")).clicked(); cancel = ui.add(egui::Button::new(t!("取消")).min_size(vec2(0.0, 34.0))).clicked(); });
        });
        if ok {
            if let Some(e) = &mut self.edit {
                let product = bom::to_product(&b.file, &b.bom, b.boards);
                e.products.retain(|p| *p != Product::default());
                e.products.push(product);
            }
            self.save_edit();
        } else if !cancel { self.bom = Some(b); }
    }
}
