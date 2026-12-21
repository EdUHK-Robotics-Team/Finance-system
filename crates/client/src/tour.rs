//! 聚焦式新手引导：压暗整个窗口，只亮出正在讲的位置，说明卡片贴在旁边。
use crate::{lang::t, theme::*, ui::{today, App, Page}};
use eframe::egui::{self, *};
use finance_core::*;

/// 加上边距后正好放得进填写页右侧那一栏，不会盖住左边的表单。
const WIDTH: f32 = 278.0;
const GAP: f32 = 14.0;
const SAMPLE: &str = "tour-sample";

pub struct Tour { at: usize, page: Page, back: Page }

struct Step { key: &'static str, page: Page, title: &'static str, lines: Vec<&'static str> }

fn steps(finance: bool) -> Vec<Step> {
    let form = || Page::Detail(SAMPLE.into());
    let mut v = vec![
        Step { key: "new", page: Page::Mine, title: t!("从“新建”开始"), lines: vec![
            t!("已经买了：选“报销”。"), t!("还没买：选“采购申请”，财务批准后再买。"), t!("想省时间：选“让 AI 帮我填”，提交前自己核对。"), t!("一次付款建一笔，买了几件商品都放在同一笔里。")] },
        Step { key: "product", page: form(), title: t!("照抄完整的商品标题"), lines: vec![
            t!("Title 逐字照抄商品页，不要缩写，简体繁体都保持原样。"), t!("每个型号至少填 1 项选型，例如 M3、10mm。"), t!("每个型号填实际付的总金额，平台减免已经算在里面。"), t!("运费和付款时用的券在下面单独填。")] },
        Step { key: "evidence", page: form(), title: t!("准备三类凭证"), lines: vec![
            t!("物流：页面要能看到“已签收”或“已送达”。"), t!("付款：微信、支付宝或银行记录，金额要看得清。"), t!("实物：多件商品尽量拍在一起。"), t!("货还没到可以先提交取得编号，到货后再补。")] },
        Step { key: "submit", page: form(), title: t!("核对合计，再提交"), lines: vec![
            t!("合计要等于付款截图上的实付金额。"), t!("港币按交易当天的汇丰汇率自动换算。"), t!("还缺什么，会列在提交按钮下面。")] },
        Step { key: "mine", page: Page::Mine, title: t!("在这里看进度"), lines: vec![
            t!("依次是：待补凭证、最终审核、已通过、已报销。"), t!("被退回时，打开申请就能看到原因，改好后重新提交。")] },
        Step { key: "sync", page: Page::Mine, title: t!("没有网络也能填"), lines: vec![
            t!("草稿保存在本机，恢复连接后自动上传。"), t!("这里显示同步状态，点一下立即同步。")] },
    ];
    if finance {
        v.extend([
            Step { key: "review", page: Page::Review, title: t!("财务：审核申请"), lines: vec![
                t!("绿色数字是待处理的笔数。"), t!("可以通过、退回或拒绝；退回和拒绝要写明原因。")] },
            Step { key: "export", page: Page::Export, title: t!("财务：导出报账"), lines: vec![
                t!("勾选已通过的申请，提交给 MIT 或 SES，系统会记录第几次。"), t!("提交后导出 Excel、FO 表格和凭证 PDF。"), t!("钱到账后再标记为已报销，标记后不能撤销。")] },
            Step { key: "team", page: Page::Team, title: t!("财务：预算与汇率"), lines: vec![
                t!("在这里填写总预算、补录汇率。"), t!("预算看板会自动计算可用预算和各领域占比。")] },
        ]);
    }
    v
}

/// 示例只放在内存里，不写入缓存，也不会上传。
fn sample(me: &User, category: Option<String>) -> Payment {
    let mut p = Payment::new(SAMPLE.into(), Kind::Reimburse, today());
    (p.owner_id, p.owner_name, p.owner_abbr) = (me.id, me.name.clone(), me.abbr.clone());
    (p.currency, p.category, p.note) = (Currency::Hkd, category, t!("示例：机械臂底座用的螺丝").into());
    p.products[0].title = "304不锈钢内六角圆柱头螺钉 M3×10 【50颗装】".into();
    p.products[0].url = "https://item.taobao.com/item.htm?id=0".into();
    let s = &mut p.products[0].skus[0];
    s.qty = 2;
    s.set_paid(Some(25.into()));
    s.specs[0].value = "M3×10".into();
    p
}

fn wanted() -> Id { Id::new("tour-wanted") }
fn found() -> Id { Id::new("tour-found") }

/// 登记一个可以被引导聚焦的位置。只有正在讲它时才滚动到可见处并记下坐标。
pub fn spot_rect(ui: &Ui, key: &'static str, rect: Rect) {
    if ui.data(|d| d.get_temp::<&'static str>(wanted())) != Some(key) { return; }
    ui.scroll_to_rect(rect, None);
    let clip = ui.clip_rect();
    let seen = Rect::from_min_max(rect.min.clamp(clip.min, clip.max), rect.max.clamp(clip.min, clip.max));
    ui.data_mut(|d| d.insert_temp(found(), seen));
}
pub fn spot<R>(ui: &mut Ui, key: &'static str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let r = ui.scope(add);
    spot_rect(ui, key, r.response.rect);
    r.inner
}

/// 卡片放在目标的右、下、左、上，取第一个放得下的；都放不下时靠窗口右下角。
fn place(target: Rect, size: Vec2, screen: Rect) -> Pos2 {
    let s = screen.shrink(10.0);
    let (max_x, max_y) = ((s.right() - size.x).max(s.left()), (s.bottom() - size.y).max(s.top()));
    let x = (target.center().x - size.x * 0.5).clamp(s.left(), max_x);
    let y = (target.center().y - size.y * 0.5).clamp(s.top(), max_y);
    [pos2(target.right() + GAP, y), pos2(x, target.bottom() + GAP), pos2(target.left() - GAP - size.x, y), pos2(x, target.top() - GAP - size.y)]
        .into_iter().find(|p| s.contains_rect(Rect::from_min_size(*p, size))).unwrap_or(pos2(max_x, max_y))
}

/// 压暗 hole 以外的部分，四角为圆角。
fn shade(screen: Rect, hole: Rect, r: f32, color: Color32) -> Mesh {
    let mut m = Mesh::default();
    for (a, b) in [(screen.min, pos2(screen.right(), hole.top())), (pos2(screen.left(), hole.bottom()), screen.max),
        (pos2(screen.left(), hole.top()), hole.left_bottom()), (hole.right_top(), pos2(screen.right(), hole.bottom()))] {
        m.add_colored_rect(Rect::from_min_max(a, b), color);
    }
    for (c, sx, sy) in [(hole.left_top(), 1.0, 1.0), (hole.right_top(), -1.0, 1.0), (hole.left_bottom(), 1.0, -1.0), (hole.right_bottom(), -1.0, -1.0)] {
        let at = m.vertices.len() as u32;
        m.colored_vertex(c, color);
        for i in 0..=8u32 {
            let (sin, cos) = (i as f32 / 8.0 * std::f32::consts::FRAC_PI_2).sin_cos();
            m.colored_vertex(c + vec2(sx * r * (1.0 - cos), sy * r * (1.0 - sin)), color);
            if i > 0 { m.add_triangle(at, at + i, at + i + 1); }
        }
    }
    m
}

impl App {
    pub fn start_tour(&mut self) {
        if self.tour.is_some() { return; }
        self.new_open = false;
        self.tour = Some(Tour { at: 0, page: self.page.clone(), back: self.back.clone() });
    }

    /// 在画页面之前切到这一步要讲的页面。
    pub fn tour_scene(&mut self, ctx: &Context) {
        ctx.data_mut(|d| { d.remove::<Rect>(found()); d.remove::<&'static str>(wanted()); });
        let (Some(tour), Some(me)) = (&self.tour, &self.me) else { return };
        let mut list = steps(me.is_finance);
        let s = list.swap_remove(tour.at.min(list.len() - 1));
        ctx.data_mut(|d| d.insert_temp(wanted(), s.key));
        let category = self.categories.iter().find(|c| !c.archived).map(|c| c.id.clone());
        self.edit = matches!(s.page, Page::Detail(_)).then(|| sample(me, category));
        (self.page, self.back) = (s.page, Page::Mine);
    }

    /// 回到引导开始前的页面；原来打开着的申请从缓存重新读取。
    fn end_tour(&mut self, ctx: &Context) {
        let Some(t) = self.tour.take() else { return };
        self.edit = None;
        self.reload();
        (self.page, self.back) = (t.page, t.back);
        if let Page::Detail(id) = self.page.clone() {
            self.page = self.back.clone();
            self.open_payment(&id);
        }
        if !self.prefs.toured { self.prefs.toured = true; self.save_prefs(ctx); }
    }

    pub fn tour_dialog(&mut self, ctx: &Context) {
        let (Some(tour), true) = (&self.tour, self.me.is_some()) else { return };
        let list = steps(self.is_finance());
        let (at, total) = (tour.at.min(list.len() - 1), list.len());
        let (s, last) = (&list[at], at + 1 == total);
        let screen = ctx.screen_rect();

        // 暗层在页面之上、卡片之下。
        let paint = ctx.layer_painter(LayerId::new(Order::Middle, Id::new("tour-shade")));
        let dim = Color32::from_black_alpha(if dark() { 175 } else { 150 });
        let target = ctx.data(|d| d.get_temp::<Rect>(found())).map(|r| r.expand(6.0).intersect(screen.shrink(3.0)));
        if let Some(r) = target {
            let go = |k: &str, v: f32| ctx.animate_value_with_time(Id::new(("tour-hole", k)), v, 0.2);
            let hole = Rect::from_min_max(pos2(go("l", r.left()), go("t", r.top())), pos2(go("r", r.right()), go("b", r.bottom())));
            let round = 12.0_f32.min(hole.width() * 0.5).min(hole.height() * 0.5).max(0.0);
            paint.add(shade(screen, hole, round, dim));
            paint.rect_stroke(hole, round, Stroke::new(2.0_f32, pal().mint), StrokeKind::Middle);
        } else { paint.rect_filled(screen, 0, dim); }

        // 每一步用不同的 id，卡片按各自内容量高度。
        let id = Id::new(("tour-card", at));
        let size = AreaState::load(ctx, id).and_then(|a| a.size).unwrap_or(vec2(WIDTH + 40.0, 260.0));
        let pos = target.map_or(screen.center() - size * 0.5, |r| place(r, size, screen));
        let area = Area::new(id).kind(UiKind::Modal).sense(Sense::hover()).order(Order::Foreground).fixed_pos(pos);
        let (mut next, mut back, mut end) = (false, false, false);
        // Modal 负责挡住页面上的点击和键盘，自带的暗层不用。
        Modal::new(id).area(area).backdrop_color(Color32::TRANSPARENT).frame(dialog().inner_margin(20).stroke(Stroke::new(1.0_f32, pal().line))).show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.label(muted(t!("新手引导 {} / {total}", at + 1)));
            ui.label(strong(s.title, 18.0));
            ui.add_space(4.0);
            for l in &s.lines {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    ui.label(RichText::new(icon::CHECK).color(pal().mint));
                    ui.add(Label::new(*l).wrap());
                });
            }
            if matches!(s.page, Page::Detail(_)) { ui.label(muted(t!("背景是示例，不会保存或提交。"))); }
            if last { ui.label(muted(t!("以后可以在“软件设定”里重看。"))); }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let plain = |ui: &mut Ui, text: RichText| ui.add(egui::Button::new(text).min_size(vec2(0.0, 34.0))).clicked();
                if !last { end = ui.add(egui::Button::new(muted(t!("跳过"))).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).min_size(vec2(0.0, 34.0))).clicked(); }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    next = primary(ui, if last { t!("完成") } else { t!("下一步") }).clicked();
                    if at > 0 { back = plain(ui, RichText::new(t!("上一步"))); }
                });
            });
        });
        ctx.input(|i| { next |= i.key_pressed(Key::ArrowRight); back |= i.key_pressed(Key::ArrowLeft); end |= i.key_pressed(Key::Escape); });
        if end || (next && last) { return self.end_tour(ctx); }
        if let Some(t) = &mut self.tour { t.at = if next { at + 1 } else if back { at.saturating_sub(1) } else { at }; }
        if next || back { ctx.request_repaint(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_stays_on_screen_and_off_the_target() {
        let size = vec2(WIDTH + 42.0, 300.0);
        for screen in [vec2(1240.0, 820.0), vec2(980.0, 620.0)].map(|s| Rect::from_min_size(Pos2::ZERO, s)) {
            let (w, h) = (screen.width(), screen.height());
            for t in [
                Rect::from_min_size(pos2(16.0, 75.0), vec2(182.0, 38.0)),
                Rect::from_min_size(pos2(16.0, h - 30.0), vec2(90.0, 16.0)),
                Rect::from_min_max(pos2(w - 332.0, 70.0), pos2(w - 26.0, 330.0)),
                Rect::from_min_max(pos2(240.0, h - 300.0), pos2(w - 349.0, h - 26.0)),
                Rect::from_min_max(pos2(234.0, 140.0), pos2(w - 349.0, 540.0)),
            ] {
                let card = Rect::from_min_size(place(t, size, screen), size);
                assert!(screen.contains_rect(card), "{t:?} {card:?}");
                assert!(!card.intersects(t), "{screen:?} {t:?} {card:?}");
            }
        }
    }

    #[test]
    fn members_are_not_shown_finance_pages() {
        assert!(steps(false).iter().all(|s| matches!(s.page, Page::Mine | Page::Detail(_))));
        assert!(steps(true).len() > steps(false).len());
    }

    #[test]
    fn sample_is_ready_to_submit() {
        let me = User { id: 1, email: String::new(), name: "Demo".into(), abbr: "DEM".into(), is_finance: false, is_admin: false, is_sysadmin: false };
        assert_eq!(sample(&me, None).problems(today()), Vec::<String>::new());
    }
}
