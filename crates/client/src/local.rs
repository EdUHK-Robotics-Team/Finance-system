//! 本机资料管理。欢迎页、登录页与软件设定共用同一套目录和备份操作。
#[cfg(target_os = "macos")]
use crate::store::archive::Backup;
use crate::{
    lang::t,
    net::Cmd,
    settings::{Look, Prefs},
    store::{usage, Outstanding, Store},
    theme::*,
    ui::App,
};
use anyhow::{ensure, Result};
use eframe::egui::*;
use finance_secret::place;
use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};
#[cfg(target_os = "macos")]
use zeroize::Zeroizing;

pub fn link(ui: &mut Ui, icon: &str, title: &str) -> bool {
    ui.add(Button::new(RichText::new(with(icon, title)).color(pal().good)).frame(false)).clicked()
}

pub fn credit(ui: &mut Ui, r: Rect, side: bool) {
    let credit = crate::setup::CREDIT;
    let (head, date) = credit.rsplit_once(", ").unwrap();
    let team = "by EdUHK Robotics Team";
    let dim = if side { Color32::from_rgb(176, 195, 185) } else { pal().muted };
    let fg = if side { Color32::from_rgb(227, 241, 233) } else { pal().ink };
    let (x, align) = if side { (r.left(), Align2::LEFT_TOP) } else { (r.right(), Align2::RIGHT_TOP) };
    for (offset, text, font, color) in [
        (0., team, FontId::proportional(11.5), dim),
        (18., head.trim_start_matches(team).trim(), FontId::new(if side { 12.6 } else { 14. }, bold()), fg),
        (39., date, FontId::new(11., bold()), dim),
    ] {
        ui.painter().text(pos2(x, r.top() + offset), align, text, font, color);
    }
}

pub fn welcome(ctx: &Context, logo: &Option<TextureHandle>, form: impl FnOnce(&mut Ui)) {
    CentralPanel::default().frame(Frame::new().fill(pal().bg)).show(ctx, |ui| {
        // 展开登录选项后重新居中，优先利用上方留白。更长的内容保留滚动条。
        let height_id = ui.id().with("welcome_height");
        let height = ui.data(|d| d.get_temp::<f32>(height_id)).unwrap_or(500.);
        let top = ((ui.available_height() - height) / 2.).max(8.);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space(top);
            let left = ui.max_rect().center().x - 420.;
            let start = pos2(left, ui.cursor().top());
            let bg = ui.painter().add(Shape::Noop);
            let content = Rect::from_min_size(start + vec2(322., 30.), vec2(480., 0.));
            let bottom = ui
                .scope_builder(UiBuilder::new().max_rect(content).layout(Layout::top_down(Align::Min)), |ui| {
                    ui.set_width(480.);
                    ui.spacing_mut().item_spacing.y = 7.;
                    form(ui);
                })
                .response
                .rect
                .bottom();
            let outer = Rect::from_min_max(start, pos2(left + 840., (bottom + 30.).max(start.y + 500.)));
            if (height - outer.height()).abs() > 0.5 {
                ui.data_mut(|d| d.insert_temp(height_id, outer.height()));
                ctx.request_repaint();
            }
            ui.painter().set(bg, Shape::rect_filled(outer, 20, pal().card));
            let rail = Rect::from_min_size(start, vec2(284., outer.height()));
            let corner = CornerRadius { nw: 20, sw: 20, ne: 0, se: 0 };
            let tint = if dark() { Color32::from_rgb(34, 56, 45) } else { Color32::from_rgb(229, 240, 233) };
            ui.painter().rect_filled(rail, corner, tint);
            ui.painter().rect_stroke(outer, 20, Stroke::new(1.0_f32, pal().line), StrokeKind::Inside);
            let mark = Rect::from_min_size(start + vec2(52., 66.), vec2(180., 77.));
            if let Some(l) = logo {
                if dark() {
                    ui.painter().rect_filled(mark.expand(9.), 12, Color32::from_rgb(236, 241, 238));
                }
                Image::new(l).paint_at(ui, mark);
            }
            credit(ui, mark.translate(vec2(0., 100.)), false);
            // 电路纹样只画在队徽栏下半部，不穿过署名和操作区。
            let pen = ui.painter().with_clip_rect(ui.clip_rect().intersect(rail));
            let color = if dark() { Color32::from_rgb(67, 107, 84) } else { Color32::from_rgb(170, 205, 186) };
            let at = |x, y| pos2(left + x, rail.bottom() - y);
            for i in 0..18 {
                for j in 1..15 {
                    pen.circle_filled(at(4. + i as f32 * 16., j as f32 * 16.), 0.9, color.gamma_multiply(0.55));
                }
            }
            for i in 0..6 {
                let n = i as f32;
                let (x, y) = (50. - 4. * n, 185. - 18. * n);
                let path = vec![
                    at(0., y),
                    at(x, y),
                    at(x + 59., y - 59.),
                    at(165. - 8. * n, y - 59.),
                    at(224. - 14. * n, 67. - 10. * n),
                    at(224. - 14. * n, 0.),
                ];
                pen.add(Shape::line(path, Stroke::new(1.5_f32, color)));
            }
            for (x, y) in [(90., 164.), (125., 54.), (116., 27.)] {
                pen.line_segment(
                    [at(x, y), if y > 100. { at(x - 44., y + 44.) } else { at(x, 0.) }],
                    Stroke::new(1.5_f32, color),
                );
                pen.circle(at(x, y), 4., tint, Stroke::new(1.5_f32, color));
            }
            ui.advance_cursor_after_rect(outer);
            ui.add_space(12.);
        });
    });
}

pub fn appearance(ui: &mut Ui, p: &mut Prefs) -> bool {
    let before = (p.trad, p.look);
    ui.horizontal(|ui| {
        ui.add_sized([58., 32.], Label::new(strong(t!("语言"), 14.)));
        for (v, name) in [(false, "简体中文"), (true, "繁體中文")] {
            if segment(ui, name, p.trad == v, 194.) {
                p.trad = v;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.add_sized([58., 32.], Label::new(strong(t!("外观"), 14.)));
        for (v, name) in [
            (Look::System, with(icon::DESKTOP, t!("跟随系统"))),
            (Look::Light, with(icon::SUN, t!("日间"))),
            (Look::Dark, with(icon::MOON, t!("夜间"))),
        ] {
            if segment(ui, &name, p.look == v, 127.) {
                p.look = v;
            }
        }
    });
    before != (p.trad, p.look)
}

fn segment(ui: &mut Ui, name: &str, on: bool, width: f32) -> bool {
    ui.add_sized(
        [width, 35.],
        Button::new(RichText::new(name).color(if on { pal().good } else { pal().muted }))
            .fill(if on { pal().mint_soft } else { pal().button })
            .stroke(Stroke::new(1.0_f32, if on { pal().mint } else { pal().line })),
    )
    .clicked()
}

pub fn location_box(ui: &mut Ui, dir: &Path, label: &str, right: Option<&str>) {
    Frame::new()
        .fill(pal().bg)
        .corner_radius(10)
        .stroke(Stroke::new(1.0_f32, pal().line))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.;
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::FOLDER_OPEN).size(19.).color(pal().good));
                ui.label(strong(label, 14.));
                if let Some(value) = right {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        chip(ui, value, pal().good, pal().mint_soft);
                    });
                }
            });
            let display = std::env::var_os("HOME")
                .and_then(|h| dir.strip_prefix(h).ok())
                .map_or_else(|| dir.to_owned(), |relative| Path::new("~").join(relative));
            ui.add(Label::new(RichText::new(display.display().to_string()).size(13.)).wrap().selectable(true))
                .on_hover_text(dir.display().to_string());
        });
}

pub fn name(dir: &Path) -> &'static str {
    if place::forced().is_some() {
        t!("测试指定的位置")
    } else if place::default_dir().as_deref() == Some(dir) {
        t!("系统默认位置")
    } else {
        t!("自定义位置")
    }
}

#[cfg(target_os = "macos")]
fn auth() -> Result<()> {
    unsafe extern "C" {
        fn finance_authenticate(reason: *const std::ffi::c_char) -> std::ffi::c_int;
    }
    let reason = std::ffi::CString::new(t!("确认本机身份以管理所有账号的财务资料"))?;
    // SAFETY: 只传入本次调用有效的 UTF-8 字符串。系统验证在后台运行。
    ensure!(unsafe { finance_authenticate(reason.as_ptr()) } == 1, "{}", t!("未通过本机身份验证，已取消操作"));
    Ok(())
}

type Shared = Arc<Mutex<Store>>;
enum Output {
    Open(Box<Store>),
    #[cfg(target_os = "macos")]
    Preview(Box<Backup>),
    Done(String),
}
#[derive(Default)]
enum Dialog {
    #[default]
    None,
    Manage,
    Move(PathBuf),
    Locate(PathBuf),
    New(PathBuf, Prefs),
    #[cfg(target_os = "macos")]
    Save(PathBuf),
    #[cfg(target_os = "macos")]
    Unlock(PathBuf),
    #[cfg(target_os = "macos")]
    Preview(Box<Backup>, Option<PathBuf>),
    Purge(Outstanding),
    Final(Outstanding, bool),
    Message(String),
}
#[derive(Default)]
pub struct Manager {
    state: Dialog,
    job: Option<mpsc::Receiver<Result<Output>>>,
    #[cfg(target_os = "macos")]
    first: Zeroizing<String>,
    #[cfg(target_os = "macos")]
    second: Zeroizing<String>,
    pub tab: usize,
    pub fresh: bool,
    #[cfg(target_os = "macos")]
    pub review: Option<crate::store::archive::Review>,
    usage: Option<(PathBuf, String)>,
    measuring: Option<mpsc::Receiver<(PathBuf, String)>>,
    pub command: Option<Cmd>,
}
impl Manager {
    pub fn settings(store: &Store) -> Self {
        let mut manager = Self { tab: 2, ..Default::default() };
        if let Some(path) = store.get("move_in_progress") {
            manager.state = Dialog::Message(t!(
                "上次迁移中断。当前使用已核对的资料库 {}。请检查两个位置，确认完整后再清理旧副本。\n{path}",
                store.dir().display()
            ));
            let _ = store.finish_move();
        }
        manager
    }
    pub fn clear_review(&mut self) {
        #[cfg(target_os = "macos")]
        {
            self.review = None;
        }
    }
    pub fn reviewing(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.review.is_some()
        }
        #[cfg(windows)]
        {
            false
        }
    }
    pub fn manage(&mut self) {
        self.state = Dialog::Manage;
    }
    pub fn refresh_size(&mut self) {
        self.usage = None;
    }
    pub fn active(&self) -> bool {
        !matches!(self.state, Dialog::None) || self.job.is_some()
    }
    pub fn locate(&mut self, d: PathBuf) {
        self.state = Dialog::Locate(d);
    }
    pub fn new_library(&mut self, d: PathBuf, p: Prefs) {
        self.state = Dialog::New(d, p);
    }
    #[cfg(target_os = "macos")]
    pub fn restore(&mut self) {
        if let Some(d) = rfd::FileDialog::new().set_title(t!("选择加密备份")).pick_file() {
            self.state = Dialog::Unlock(d);
        }
    }
    #[cfg(target_os = "macos")]
    fn backup(&mut self) {
        let file = format!("Finance-{}.enc", chrono::Local::now().format("%Y%m%d-%H%M%S"));
        if let Some(d) =
            rfd::FileDialog::new().set_title(t!("将备份保存在资料文件夹之外")).set_file_name(file).save_file()
        {
            self.state = Dialog::Save(d);
        }
    }
    fn run(&mut self, ctx: &Context, work: impl FnOnce() -> Result<Output> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.job = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }
    fn controls(&mut self, ui: &mut Ui, dir: &Path) {
        ui.horizontal_wrapped(|ui| {
            #[cfg(windows)]
            if ui.button(with(icon::FOLDER_OPEN, t!("在资源管理器中打开"))).clicked() {
                if let Err(e) = open::that_detached(dir) {
                    self.state = Dialog::Message(e.to_string());
                }
            }
            #[cfg(target_os = "macos")]
            if ui.button(with(icon::FOLDER_OPEN, t!("在 Finder 中显示"))).clicked() {
                if let Err(e) = std::process::Command::new("/usr/bin/open").arg("-R").arg(dir).spawn() {
                    self.state = Dialog::Message(format!("{e}"));
                }
            }
            if place::forced().is_none() && ui.button(with(icon::ARROWS_LEFT_RIGHT, t!("更改位置…"))).clicked() {
                if let Some(folder) = rfd::FileDialog::new().set_title(t!("选择新的资料位置")).pick_folder() {
                    let to = place::inside(&folder);
                    if dir != to {
                        self.state = Dialog::Move(to);
                    }
                }
            }
            if link(ui, icon::COPY, t!("复制路径")) {
                ui.ctx().copy_text(dir.display().to_string());
            }
        });
    }
    fn size(&mut self, dir: &Path) -> String {
        if let Some(rx) = &self.measuring {
            if let Ok(value) = rx.try_recv() {
                self.usage = Some(value);
                self.measuring = None;
            }
        }
        if let Some((path, size)) = &self.usage {
            if path == dir {
                return size.clone();
            }
        }
        if self.measuring.is_none() {
            let (tx, rx) = mpsc::channel();
            self.measuring = Some(rx);
            let path = dir.to_owned();
            std::thread::spawn(move || {
                let size = usage(&path)
                    .map(|n| format!("{:.1} MB", n as f64 / 1_000_000.))
                    .unwrap_or_else(|_| t!("暂时无法统计").into());
                let _ = tx.send((path, size));
            });
        }
        t!("正在统计…").into()
    }

    pub fn running(&self) -> bool {
        self.job.is_some()
    }

    pub fn dialog(&mut self, ctx: &Context, store: Option<&Shared>) -> Option<Store> {
        if let Some(rx) = &self.job {
            match rx.try_recv() {
                Ok(value) => {
                    self.job = None;
                    self.state = match value {
                        Ok(Output::Open(s)) => return Some(*s),
                        #[cfg(target_os = "macos")]
                        Ok(Output::Preview(b)) => Dialog::Preview(b, None),
                        Ok(Output::Done(msg)) => Dialog::Message(msg),
                        Err(e) => Dialog::Message(format!("{e:#}")),
                    };
                }
                Err(mpsc::TryRecvError::Empty) => {
                    if ctx.input(|i| i.viewport().close_requested()) {
                        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                    }
                    Modal::new("local_job".into()).frame(dialog()).show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(t!("正在处理本机资料，请稍候…"));
                        });
                    });
                    ctx.request_repaint_after(Duration::from_millis(150));
                    return None;
                }
                Err(_) => {
                    self.job = None;
                    self.state = Dialog::Message(t!("操作意外中断，请重新检查资料位置。").into());
                }
            }
        }
        if !self.active() {
            return None;
        }
        let mut current = std::mem::take(&mut self.state);
        let mut close = false;
        let r=Modal::new("local_files".into()).frame(dialog()).show(ctx,|ui|{
            ui.set_width(458.);
            ui.set_max_height(ctx.screen_rect().height()-90.);
            ScrollArea::vertical().id_salt(std::mem::discriminant(&current)).show(ui,|ui|{
                ui.set_width(448.);
                ui.spacing_mut().item_spacing.y=9.;
                let head=match &current {
                    Dialog::Manage=>t!("管理本机资料"),Dialog::Move(_)=>t!("迁移本机资料"),
                    Dialog::New(..)=>t!("另建空资料库？"),Dialog::Locate(_)=>t!("使用已有资料？"),
                    #[cfg(target_os = "macos")]
                    Dialog::Save(_)=>t!("备份本机资料"),
                    #[cfg(target_os = "macos")]
                    Dialog::Unlock(_)=>t!("打开加密备份"),
                    #[cfg(target_os = "macos")]
                    Dialog::Preview(..)=>t!("确认恢复范围"),
                    Dialog::Purge(n) if n.total()!=0=>t!("还有资料未上传"),
                    Dialog::Purge(_)=>t!("清除这台电脑上的资料？"),Dialog::Final(..)=>t!("最后确认"),
                    _=>t!("本机资料"),
                };
                ui.label(strong(head,20.));
                match &mut current {
                    Dialog::Manage=>{
                        let dir=store.unwrap().lock().unwrap().dir().to_owned();
                        location_box(ui,&dir,name(&dir),None);
                        if let Some(previous)=store.unwrap().lock().unwrap().get("previous_location"){
                            ui.label(muted(t!("另建资料库前的位置　{previous}")));
                        }
                        self.controls(ui,&dir);
                        #[cfg(target_os = "macos")]
                        if place::forced().is_none() && link(ui,icon::CLOCK_COUNTER_CLOCKWISE,t!("从备份恢复…")) { self.restore(); }
                        ui.label(muted(t!("迁移后仍需登录原账号才能查看申请。请用这里的“更改位置”移动整个资料文件夹。")));
                        close=ui.button(t!("完成")).clicked();
                    }
                    Dialog::Locate(d)=>{
                        location_box(ui,d,t!("将使用这个文件夹"),None);
                        ui.label(t!("将检查资料库版本和完整性，验证成功后沿用原偏好。"));
                        if actions(ui,&mut close,t!("继续使用"),true,false){
                            let d=d.clone();
                            self.run(ctx,move||{
                                ensure!(!place::looks_synced(&d.canonicalize()?), "{}",t!("不能放在云盘里"));
                                #[cfg(target_os = "macos")]
                                auth()?;
                                let s=Store::existing(&d)?;
                                place::save(&d)?;
                                Ok(Output::Open(Box::new(s)))
                            });
                        }
                    }
                    Dialog::New(d,p)=>{
                        if let place::Place::Missing(old)=place::find(){location_box(ui,&old,t!("上次使用的位置"),None);}
                        location_box(ui,d,t!("新位置"),None);
                        notice(ui,t!("旧位置的未上传资料不会出现在新资料库中。请记下原路径，重新连接后可找回。"),pal().amber,pal().amber_soft);
                        if actions(ui,&mut close,t!("确认另建"),true,false){
                            let (d,p)=(d.clone(),p.clone());
                            self.run(ctx,move||{
                                ensure!(!d.try_exists()? && !place::looks_synced(&d) && !place::looks_synced(&d.parent().unwrap().canonicalize()?), "{}",t!("请选择全新的本机位置"));
                                Ok(Output::Open(Box::new(crate::setup::begin(&d,&p)?)))
                            });
                        }
                    }
                    Dialog::Move(to)=>{
                        let shared=store.unwrap().clone();
                        let dir=shared.lock().unwrap().dir().to_owned();
                        location_box(ui,&dir,t!("原位置"),Some(&self.size(&dir)));
                        location_box(ui,to,t!("新位置"),None);
                        ui.label(t!("所有账号的草稿、凭证和偏好会一起迁移。核对成功后才删除旧资料。"));
                        let valid=!place::looks_synced(to);
                        if !valid{notice(ui,t!("不能放在云盘里，请换一个位置。"),pal().red,pal().red_soft);}
                        if actions(ui,&mut close,t!("迁移资料"),valid,false){
                            let to=to.clone();
                            self.run(ctx,move||{
                                #[cfg(target_os = "macos")]
                                auth()?;
                                let mut s=shared.lock().unwrap();
                                ensure!(place::find()==place::Place::Ready(dir),"{}",t!("位置已改变，请重新打开程序。"));
                                let left=s.relocate(&to,|_|Ok(place::save(&to)?))?;
                                Ok(Output::Done(match left{
                                    None=>t!("资料已移到 {}",to.display()),
                                    Some(old)=>t!("已切换到 {}，旧文件未能清除，请核对原位置 {}",to.display(),old.display()),
                                }))
                            });
                        }
                    }
                    #[cfg(target_os = "macos")]
                    Dialog::Save(file)=>{
                        ui.label(t!("包含所有账号的未上传草稿、待上传凭证和偏好，不包含登录令牌。已同步的资料可在登录后重新下载。"));
                        location_box(ui,file,t!("备份文件"),None);
                        password(ui,t!("备份密码（至少 12 个字符）"),&mut self.first);
                        password(ui,t!("再次输入密码"),&mut self.second);
                        ui.label(muted(t!("请另行保存密码，忘记密码将无法恢复。建议将备份存到另一块磁盘。")));
                        let valid=self.first.trim().chars().count()>=12 && self.first==self.second;
                        if !self.second.is_empty()&&self.first!=self.second{ui.colored_label(pal().red,t!("两次密码不一致"));}
                        if actions(ui,&mut close,t!("创建加密备份"),valid,false){
                            let (shared,file,key)=(store.unwrap().clone(),file.clone(),std::mem::take(&mut self.first));
                            self.run(ctx,move||{
                                #[cfg(target_os = "macos")]
                                auth()?;
                                let (snapshot,source)={let s=shared.lock().unwrap();(s.snapshot()?,s.dir().to_owned())};
                                snapshot.write(&file,&key,&source)?;
                                let stamp=chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
                                shared.lock().unwrap().set("last_backup",&stamp)?;
                                Ok(Output::Done(t!("备份已加密并通过回读校验，保存在 {}",file.display())))
                            });
                        }
                    }
                    #[cfg(target_os = "macos")]
                    Dialog::Unlock(file)=>{
                        location_box(ui,file,t!("所选备份"),None);
                        password(ui,t!("备份密码"),&mut self.first);
                        if actions(ui,&mut close,t!("解密并核对"),!self.first.is_empty(),false){
                            let (file,key)=(file.clone(),std::mem::take(&mut self.first));
                            self.run(ctx,move||Ok(Output::Preview(Box::new(Backup::read(&file,&key)?.0))));
                        }
                    }
                    #[cfg(target_os = "macos")]
                    Dialog::Preview(b,target)=>{
                        let counts=b.counts();
                        ui.label(t!("备份时间　{}",b.created));
                        ui.label(t!("原服务器　{}",b.server));
                        ui.label(t!("{} 份待上传草稿，{} 张待上传凭证",counts.drafts,counts.images));
                        if let Some(d)=target.as_ref(){location_box(ui,d,t!("恢复到新文件夹"),None);}
                        if ui.button(with(icon::FOLDER_OPEN,t!("选择恢复位置…"))).clicked(){
                            if let Some(folder)=rfd::FileDialog::new().pick_folder(){
                                *target=Some(folder.join(format!("{}-{}",place::NAME,chrono::Local::now().format("%Y%m%d-%H%M%S"))));
                            }
                        }
                        notice(ui,t!("请核实原服务器地址。保留原资料，恢复后需重新登录原账号，核对差异后才能上传。"),pal().good,pal().mint_soft);
                        if let Some(s)=store{
                            let d=s.lock().unwrap().dir().to_owned();
                            ui.label(muted(t!("当前资料仍保留在 {}",d.display())));
                        }
                        if actions(ui,&mut close,t!("恢复到新文件夹"),target.is_some(),false){
                            let shared=store.cloned();
                            let Dialog::Preview(backup,Some(to))=std::mem::take(&mut current) else{unreachable!()};
                            self.run(ctx,move||{
                                #[cfg(target_os = "macos")]
                                auth()?;
                                let active=shared.as_ref().map(|s|s.lock().unwrap());
                                if let Some(s)=&active{ensure!(place::find()==place::Place::Ready(s.dir().to_owned()),"{}",t!("位置已改变，请重新打开程序。"));}
                                let restored=backup.restore(&to,active.as_ref().map(|s|s.dir()),place::save)?;
                                Ok(Output::Open(Box::new(restored)))
                            });
                        }
                    }
                    Dialog::Purge(counts)=>{
                        let dir=store.unwrap().lock().unwrap().dir().to_owned();
                        location_box(ui,&dir,t!("将清除的资料文件夹"),None);
                        ui.label(t!("清除本机所有账号的资料、偏好和登录信息并退出。服务器记录、导出文件和独立备份不受影响。"));
                        #[cfg(target_os = "macos")]
                        ui.label(muted(t!("应用内的确认无法阻止 Finder 或 AppCleaner 删除资料。")));
                        if counts.total()>0{
                            notice(ui,&t!("共有 {} 份草稿和 {} 张凭证未上传，已计入其他账号暂存的项目。",counts.drafts,counts.images),pal().amber,pal().amber_soft);
                            ui.horizontal(|ui|{
                                if danger(ui,t!("仍要清除…")).clicked(){self.state=Dialog::Final(*counts,false);}
                                close=ui.button(t!("取消")).clicked();
                                #[cfg(target_os = "macos")]
                                if primary(ui,t!("先备份…")).clicked(){self.backup();}
                            });
                        }else if actions(ui,&mut close,t!("清除并退出"),true,true){self.command=Some(Cmd::Purge(*counts));close=true;}
                    }
                    Dialog::Final(counts,checked)=>{
                        notice(ui,t!("继续清除会永久删除未上传的资料，服务器无法帮你找回。"),pal().red,pal().red_soft);
                        ui.checkbox(checked,t!("我已了解并接受删除这台电脑上所有账号的本机资料。"));
                        if actions(ui,&mut close,t!("清除并退出"),*checked,true){self.command=Some(Cmd::Purge(*counts));close=true;}
                    }
                    Dialog::Message(msg)=>{ui.add(Label::new(msg.as_str()).wrap());close=ui.button(t!("关闭")).clicked();}
                    Dialog::None=>{}
                }
            });
        });
        if !self.active() && !close && !r.should_close() {
            self.state = current;
        } else {
            #[cfg(target_os = "macos")]
            {
                self.first = Default::default();
                self.second = Default::default();
            }
        }
        None
    }
}

fn actions(ui: &mut Ui, close: &mut bool, text: &str, enabled: bool, destructive: bool) -> bool {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.), Layout::right_to_left(Align::Center), |ui| {
        let click = ui
            .add_enabled_ui(enabled, |ui| if destructive { danger(ui, text) } else { primary(ui, text) })
            .inner
            .clicked();
        let cancel = ui.button(t!("取消"));
        if destructive && !ui.memory(|m| m.has_focus(cancel.id)) && ui.memory(|m| m.focused().is_none()) {
            cancel.request_focus();
        }
        *close = cancel.clicked();
        click
    })
    .inner
}

#[cfg(target_os = "macos")]
fn password(ui: &mut Ui, title: &str, text: &mut String) {
    ui.label(muted(title));
    ui.add(TextEdit::singleline(text).password(true).desired_width(f32::INFINITY).margin(vec2(10., 7.)));
}

impl App {
    pub fn file_dialog(&mut self, ctx: &Context) {
        if let Some(s) = self.local.dialog(ctx, Some(&self.store)) {
            *self = App::new(ctx, s);
            self.toast(t!("已恢复到新位置。请登录原账号核对资料。"), false);
            ctx.request_repaint();
        }
        if let Some(cmd) = self.local.command.take() {
            self.send(cmd);
        }
    }

    pub fn local_card(&mut self, ui: &mut Ui) {
        let (dir, counts, previous) = {
            let s = self.store.lock().unwrap();
            (s.dir().to_owned(), s.outstanding(), s.get("previous_location"))
        };
        let size = self.local.size(&dir);
        let ready = self.busy == 0 && self.tour.is_none();
        let n = self.list.iter().filter(|x| x.1).count() + self.pending.len();
        card(ui, |ui| {
            ui.horizontal(|ui| {
                heading(ui, icon::HARD_DRIVE, t!("资料存放位置"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (mark, label) = if self.offline.is_some() {
                        (icon::CLOUD_SLASH, t!("离线，{} 项待上传", n))
                    } else if n > 0 {
                        (icon::CLOUD_ARROW_UP, t!("{n} 项待上传"))
                    } else if let Some(d) = self.last_sync {
                        (icon::CLOUD_CHECK, t!("已同步 {}", d.format("%H:%M")))
                    } else {
                        (icon::ARROWS_CLOCKWISE, t!("正在连接…").into())
                    };
                    let (fg, bg) = if n > 0 || self.offline.is_some() {
                        (pal().amber, pal().amber_soft)
                    } else {
                        (pal().good, pal().mint_soft)
                    };
                    chip(ui, &with(mark, label), fg, bg);
                });
            });
            location_box(ui, &dir, name(&dir), Some(&size));
            if place::forced().is_none() && place::default_dir().as_ref() != Some(&dir) {
                ui.label(muted(t!("默认目录保留 location.txt，用来记录这个位置。")));
            }
            if let Some(previous) = previous {
                ui.label(muted(t!("另建资料库前的位置　{previous}")));
            }
            match &counts {
                Ok(c) if c.total() > 0 => notice(
                    ui,
                    &t!(
                        "本机共 {} 份草稿和 {} 张凭证待上传，含其他账号暂存的项目。清理前请先保存或同步。",
                        c.drafts,
                        c.images
                    ),
                    pal().amber,
                    pal().amber_soft,
                ),
                Err(_) => notice(ui, t!("无法核对待上传数量，已暂停清除。"), pal().red, pal().red_soft),
                _ => {}
            }
            ui.add_enabled_ui(ready, |ui| self.local.controls(ui, &dir));
        });
        #[cfg(target_os = "macos")]
        card(ui, |ui| {
            let last = self.store.lock().unwrap().get("last_backup");
            ui.horizontal(|ui| {
                heading(ui, icon::SHIELD_CHECK, t!("备份与恢复"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(muted(last.map_or_else(|| t!("尚无本机备份").to_string(), |s| t!("上次备份　{s}"))));
                });
            });
            ui.label(muted(t!("备份包含未上传的草稿和凭证。请将加密备份保存在外部磁盘，避免一起被清理。")));
            ui.add_enabled_ui(ready, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if primary(ui, &with(icon::ARCHIVE, t!("备份本机资料…"))).clicked() {
                        self.local.backup();
                    }
                    if place::forced().is_none()
                        && ui.button(with(icon::CLOCK_COUNTER_CLOCKWISE, t!("从备份恢复…"))).clicked()
                    {
                        self.local.restore();
                    }
                })
            });
        });
        ui.add_space(5.);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 165.);
                ui.label(strong(t!("清除本机资料"), 14.));
                ui.label(muted(t!("会退出登录。服务器记录、导出文件和独立备份不受影响。")));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Ok(counts) = counts {
                    if ui
                        .add_enabled_ui(ready, |ui| {
                            ui.add(
                                Button::new(RichText::new(with(icon::TRASH, t!("清除资料…"))).color(pal().red))
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::new(1.0_f32, pal().red.gamma_multiply(0.52)))
                                    .min_size(vec2(0., 34.)),
                            )
                        })
                        .inner
                        .clicked()
                    {
                        self.local.state = Dialog::Purge(counts);
                    }
                }
            });
        });
    }

    #[cfg(target_os = "macos")]
    pub fn review_screen(&mut self, ctx: &Context) {
        let logo = self.logo.clone();
        welcome(ctx, &logo, |ui| {
            ui.label(strong(t!("核对恢复的资料"), 23.));
            ui.label(muted(t!("已暂停上传。只核对当前账号，其他账号的资料仍在本机暂存。")));
            ui.label(&self.server);
            ui.label(self.me.as_ref().unwrap().email.clone());
            if let Some(review) = &self.local.review {
                ScrollArea::vertical().id_salt("restore_compare").max_height(210.).show(ui, |ui| {
                    for line in &review.lines {
                        ui.label(line);
                    }
                });
                ui.label(muted(t!("确认后才会同步。其他设备已修改的记录会保留为冲突副本。")));
                if primary(ui, t!("已核对，继续同步")).clicked() {
                    let r = self.store.lock().unwrap().allow_upload(review);
                    match r {
                        Ok(()) => {
                            self.local.review = None;
                            self.reload();
                            self.next_sync = std::time::Instant::now();
                        }
                        Err(e) => self.toast(e.to_string(), true),
                    }
                }
            } else if self.busy > 0 {
                ui.spinner();
                ui.label(t!("正在读取服务器版本…"));
            } else if ui.button(t!("重新核对")).clicked() {
                self.next_sync = std::time::Instant::now();
            }
            if self.busy == 0 && ui.button(t!("保留资料并返回登录")).clicked() {
                let r = self.store.lock().unwrap().revoke();
                if let Err(e) = r {
                    self.toast(e.to_string(), true);
                } else {
                    self.me = None;
                    self.local.review = None;
                    self.list.clear();
                    self.pending.clear();
                    self.textures.clear();
                }
            }
        });
        self.overlays(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn final_confirmation_is_compact_and_escape_cancels() {
        let _guard = crate::lang::TEST_LANGUAGE.lock().unwrap();
        let ctx = Context::default();
        install(&ctx).unwrap();
        let mut manager =
            Manager { state: Dialog::Final(Outstanding { drafts: 1, images: 0 }, false), ..Default::default() };
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1240., 820.));
        let mut frame = |events| {
            ctx.run(RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ctx| {
                follow(ctx);
                manager.dialog(ctx, None);
            })
        };
        for _ in 0..4 {
            let _ = frame(vec![]);
        }
        let y: Vec<_> = frame(vec![])
            .shapes
            .into_iter()
            .filter_map(|shape| if let Shape::Text(t) = shape.shape { Some(t.pos.y) } else { None })
            .collect();
        assert!(
            !y.is_empty()
                && y.iter().copied().fold(0., f32::max) - y.iter().copied().fold(screen.height(), f32::min) < 225.
        );
        let _ = frame(vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]);
        assert!(!manager.active() && manager.command.is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn backup_buttons_fit_the_smallest_window() {
        let _guard = crate::lang::TEST_LANGUAGE.lock().unwrap();
        let ctx = Context::default();
        install(&ctx).unwrap();
        let mut manager = Manager { state: Dialog::Save("/Volumes/Backup/Finance.enc".into()), ..Default::default() };
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(980., 620.));
        for trad in [true, false] {
            crate::lang::set_trad(trad);
            let mut frame = || {
                ctx.run(RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
                    follow(ctx);
                    manager.dialog(ctx, None);
                })
            };
            for _ in 0..4 {
                let _ = frame();
            }
            assert!(
                frame().shapes.into_iter().any(|shape| {
                    if let Shape::Text(t) = shape.shape {
                        let rect = Rect::from_min_size(t.pos, t.galley.size());
                        t.galley.text().contains(t!("创建加密备份"))
                            && shape.clip_rect.intersect(screen).contains_rect(rect)
                    } else {
                        false
                    }
                }),
                "创建按钮被遮挡"
            );
        }
    }
}
