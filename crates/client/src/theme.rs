use eframe::egui::{self, *};
pub use egui_phosphor::regular as icon;
use finance_core::{Action, EvidenceKind, Status};
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Palette {
    pub ink: Color32, pub muted: Color32, pub line: Color32, pub bg: Color32, pub card: Color32, pub field: Color32,
    pub side: Color32, pub side_on: Color32,
    /// 文字与描边用的绿色；`mint_fill` 是配白字的按钮底色。
    pub mint: Color32, pub mint_fill: Color32, pub mint_soft: Color32, pub good: Color32,
    pub amber: Color32, pub amber_soft: Color32, pub red: Color32, pub red_soft: Color32, pub blue: Color32, pub blue_soft: Color32, pub grey_soft: Color32,
    pub button: Color32, pub button_line: Color32, pub hover: Color32, pub press: Color32,
    /// 预算占比条专用，两套都通过了色觉障碍区分度检查。
    pub part_paid: Color32, pub part_pending: Color32, pub part_free: Color32,
}
const fn c(x: u32) -> Color32 { Color32::from_rgb((x >> 16) as u8, (x >> 8) as u8, x as u8) }

/// 侧栏颜色取自队徽 #414F49 并加深。
static LIGHT: Palette = Palette {
    ink: c(0x1d2622), muted: c(0x6b7a73), line: c(0xdfe6e2), bg: c(0xf3f7f5), card: c(0xffffff), field: c(0xffffff), side: c(0x222d28), side_on: c(0x36453e),
    mint: c(0x189162), mint_fill: c(0x189162), mint_soft: c(0xdef5ea), good: c(0x0c6643),
    amber: c(0x8a4b00), amber_soft: c(0xffeecd), red: c(0xbe312a), red_soft: c(0xfde7e4), blue: c(0x265cbe), blue_soft: c(0xe3ecfe), grey_soft: c(0xebefed),
    button: c(0xecf2ef), button_line: c(0xccd6d1), hover: c(0xe0eae5), press: c(0xd2e2da),
    part_paid: c(0x265cbe), part_pending: c(0xd98a00), part_free: c(0x189162),
};
static DARK: Palette = Palette {
    ink: c(0xe6ece9), muted: c(0x9aaba3), line: c(0x313d38), bg: c(0x131917), card: c(0x1c2421), field: c(0x151c19), side: c(0x0e1311), side_on: c(0x26322d),
    mint: c(0x48cf98), mint_fill: c(0x15805a), mint_soft: c(0x173a2c), good: c(0x7fe0b5),
    amber: c(0xf5bd62), amber_soft: c(0x3b2c10), red: c(0xff9389), red_soft: c(0x45211e), blue: c(0x9dbeff), blue_soft: c(0x1e2f52), grey_soft: c(0x2a3531),
    button: c(0x283430), button_line: c(0x3c4b45), hover: c(0x313f3a), press: c(0x3a4b44),
    part_paid: c(0x6f9cf5), part_pending: c(0xe0a030), part_free: c(0x1a8f5e),
};
static IS_DARK: AtomicBool = AtomicBool::new(false);
pub fn pal() -> &'static Palette { if dark() { &DARK } else { &LIGHT } }
pub fn dark() -> bool { IS_DARK.load(Ordering::Relaxed) }
/// 每帧开始时调用，使“跟随系统”即时生效。
pub fn follow(ctx: &Context) { IS_DARK.store(ctx.theme() == Theme::Dark, Ordering::Relaxed); }

pub fn bold() -> FontFamily { FontFamily::Name("bold".into()) }

#[cfg(not(bundled_fonts))]
macro_rules! font { ($name:literal) => { FontData::from_static(include_bytes!(concat!("../assets/", $name))) } }
#[cfg(bundled_fonts)]
macro_rules! font { ($name:literal) => { FontData::from_owned(bundled(&std::env::current_exe()?, $name)?) } }

/// 读取 .app 里的字体。经符号链接启动时，要先找到程序真正的位置。
#[cfg(any(bundled_fonts, test))]
fn bundled(exe: &std::path::Path, name: &str) -> anyhow::Result<Vec<u8>> {
    use anyhow::Context as _;
    let exe = exe.canonicalize()?;
    let file = exe.parent().and_then(|p| p.parent()).context("程序位置不正确")?.join("Resources").join(name);
    std::fs::read(&file).with_context(|| format!("应用不完整，请重新安装。缺少 {}", file.display()))
}

pub fn install(ctx: &Context) -> anyhow::Result<()> {
    let mut f = FontDefinitions::empty();
    f.font_data.insert("r".into(), font!("NotoSansSC-Regular.otf").into());
    f.font_data.insert("b".into(), font!("NotoSansSC-Bold.otf").into());
    // 图标字体排在最后，只补中文字体没有的字符。
    f.font_data.insert("icon".into(), egui_phosphor::Variant::Regular.font_data().into());
    for fam in [FontFamily::Proportional, FontFamily::Monospace] { f.families.insert(fam, vec!["r".into(), "icon".into()]); }
    f.families.insert(bold(), vec!["b".into(), "r".into(), "icon".into()]);
    ctx.set_fonts(f);
    // 系统没有提供偏好时用日间。
    ctx.options_mut(|o| o.fallback_theme = Theme::Light);
    for (theme, p) in [(Theme::Light, &LIGHT), (Theme::Dark, &DARK)] { ctx.style_mut_of(theme, |s| style(s, p)); }
    Ok(())
}

fn style(s: &mut Style, p: &Palette) {
    s.text_styles = [(TextStyle::Small, 12.0), (TextStyle::Body, 14.0), (TextStyle::Button, 14.0), (TextStyle::Monospace, 13.0)].into_iter()
        .map(|(t, z)| (t, FontId::proportional(z))).chain([(TextStyle::Heading, FontId::new(22.0, bold()))]).collect();
    s.spacing.item_spacing = vec2(8.0, 8.0);
    s.spacing.button_padding = vec2(12.0, 6.0);
    s.spacing.interact_size.y = 30.0;
    s.spacing.scroll = style::ScrollStyle::thin();
    let v = &mut s.visuals;
    v.panel_fill = p.bg;
    v.window_fill = p.card;
    v.faint_bg_color = p.bg;
    v.window_stroke = Stroke::new(1.0_f32, p.line);
    v.window_corner_radius = 14.into();
    v.extreme_bg_color = p.field;
    v.override_text_color = None;
    v.selection.bg_fill = p.mint_soft;
    v.selection.stroke = Stroke::new(1.0_f32, p.mint);
    v.hyperlink_color = p.mint;
    let w = &mut v.widgets;
    for (x, bg, line) in [(&mut w.noninteractive, p.card, p.line), (&mut w.inactive, p.button, p.button_line), (&mut w.hovered, p.hover, p.mint), (&mut w.active, p.press, p.mint), (&mut w.open, p.hover, p.mint)] {
        x.bg_fill = bg;
        x.weak_bg_fill = bg;
        x.bg_stroke = Stroke::new(1.0_f32, line);
        x.fg_stroke = Stroke::new(1.0_f32, p.ink);
        x.corner_radius = 8.into();
        x.expansion = 0.0;
    }
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new().fill(pal().card).stroke(Stroke::new(1.0_f32, pal().line)).corner_radius(14).inner_margin(18).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    }).inner
}

pub fn dialog() -> Frame { Frame::new().fill(pal().card).corner_radius(16).inner_margin(22) }

pub fn strong(s: impl Into<String>, size: f32) -> RichText { RichText::new(s).font(FontId::new(size, bold())).color(pal().ink) }
pub fn muted(s: impl Into<String>) -> RichText { RichText::new(s).size(12.5).color(pal().muted) }

/// 图标加文字。图标只辅助辨认，不能单独代替文字。
pub fn with(icon: &str, text: impl std::fmt::Display) -> String { format!("{icon} {text}") }

/// 卡片标题，前面带绿色图标。
pub fn heading(ui: &mut Ui, icon: &str, text: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        ui.label(RichText::new(icon).size(18.0).color(pal().mint));
        ui.label(strong(text, 16.0));
    });
}

pub fn status_icon(s: Status) -> &'static str {
    match s {
        Status::Draft => icon::PENCIL_SIMPLE,
        Status::Submitted => icon::HOURGLASS_MEDIUM,
        Status::AwaitingEvidence => icon::CAMERA,
        Status::Returned => icon::ARROW_U_UP_LEFT,
        Status::FinalReview => icon::MAGNIFYING_GLASS,
        Status::Approved => icon::CHECK_CIRCLE,
        Status::Sent => icon::BUILDINGS,
        Status::Paid => icon::HAND_COINS,
        Status::Rejected => icon::X_CIRCLE,
    }
}
pub fn evidence_icon(k: EvidenceKind) -> &'static str {
    match k { EvidenceKind::Delivered => icon::TRUCK, EvidenceKind::Payment => icon::RECEIPT, EvidenceKind::Photo => icon::CAMERA }
}
pub fn action_icon(a: Action) -> &'static str {
    match a {
        Action::Submit => icon::PAPER_PLANE_TILT,
        Action::Withdraw | Action::Return => icon::ARROW_U_UP_LEFT,
        Action::Approve => icon::CHECK,
        Action::Reject => icon::X,
        Action::MarkPaid => icon::HAND_COINS,
    }
}

pub fn primary(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(RichText::new(text).font(FontId::new(14.0, bold())).color(Color32::WHITE)).fill(pal().mint_fill).stroke(Stroke::NONE).min_size(vec2(0.0, 34.0)))
}
pub fn danger(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(RichText::new(text).color(pal().red)).fill(pal().red_soft).stroke(Stroke::NONE).min_size(vec2(0.0, 34.0)))
}

/// 按文字大小直接绘制：放进 Frame 会在列表行里被拉到整行高。
pub fn chip(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) -> Response {
    let g = ui.painter().layout_no_wrap(text.into(), FontId::proportional(12.5), fg);
    let (r, hit) = ui.allocate_exact_size(g.size() + vec2(20.0, 8.0), Sense::hover());
    ui.painter().rect_filled(r, 20, bg);
    ui.painter().galley(r.center() - g.size() * 0.5, g, fg);
    hit.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, text));
    hit
}

pub fn status_chip(ui: &mut Ui, s: Status, text: &str) -> Response {
    let (fg, bg) = status_colors(s);
    chip(ui, &with(status_icon(s), text), fg, bg)
}

pub fn status_colors(s: Status) -> (Color32, Color32) {
    match s {
        Status::Draft => (pal().muted, pal().grey_soft),
        Status::Submitted | Status::FinalReview | Status::Sent => (pal().blue, pal().blue_soft),
        Status::AwaitingEvidence | Status::Returned => (pal().amber, pal().amber_soft),
        Status::Approved | Status::Paid => (pal().good, pal().mint_soft),
        Status::Rejected => (pal().red, pal().red_soft),
    }
}

pub fn notice(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    Frame::new().fill(bg).corner_radius(10).inner_margin(Margin::symmetric(14, 9)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let mark = if fg == pal().red { icon::WARNING_CIRCLE } else if fg == pal().amber { icon::WARNING } else { return drop(ui.label(RichText::new(text).color(fg))) };
        ui.horizontal_top(|ui| {
            ui.label(RichText::new(mark).size(16.0).color(fg));
            ui.add(Label::new(RichText::new(text).color(fg)).wrap());
        });
    });
}

pub fn texture(ctx: &Context, name: &str, bytes: &[u8], max: u32) -> Option<TextureHandle> {
    let mut img = image::load_from_memory(bytes).ok()?;
    if img.width().max(img.height()) > max { img = img.thumbnail(max, max); }
    let img = img.to_rgba8();
    let ci = ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &img);
    Some(ctx.load_texture(name, ci, TextureOptions { mipmap_mode: Some(TextureFilter::Linear), ..TextureOptions::LINEAR }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn bundled_font_is_found_through_a_symlink() {
        let root = std::env::temp_dir().join(format!("fin-font-{}", uuid::Uuid::new_v4()));
        let app = root.join("A.app/Contents");
        for d in ["MacOS", "Resources"] { std::fs::create_dir_all(app.join(d)).unwrap(); }
        std::fs::write(app.join("MacOS/app"), "").unwrap();
        std::fs::write(app.join("Resources/f.otf"), "font").unwrap();
        let link = root.join("link");
        std::os::unix::fs::symlink(app.join("MacOS/app"), &link).unwrap();
        assert_eq!(bundled(&link, "f.otf").unwrap(), b"font");
        assert!(bundled(&link, "none.otf").unwrap_err().to_string().contains("重新安装"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
