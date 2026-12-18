use super::*;
use crate::local::{self, appearance, link, location_box};

impl Setup {
    pub(super) fn show(&mut self, ctx: &Context) -> Option<Store> {
        let mut done = None;
        let logo = self.logo.clone();
        local::welcome(ctx, &logo, |ui| {
            if let Some(missing) = self.missing.clone() {
                ui.label(strong(t!("找不到原来的资料"), 24.));
                ui.label(muted(t!("如果资料在移动硬盘上，请连接硬盘后重试。")));
                location_box(ui, &missing, t!("上次使用的位置"), None);
                notice(
                    ui,
                    t!("原来的文件夹可能还有未上传的草稿和凭证。这里不会自动新建或覆盖资料。"),
                    pal().amber,
                    pal().amber_soft,
                );
                ui.horizontal_wrapped(|ui| {
                    if ui.button(with(icon::FOLDER_OPEN, t!("查找原文件夹…"))).clicked() {
                        if let Some(d) = rfd::FileDialog::new().set_title(t!("选择原来的资料文件夹")).pick_folder()
                        {
                            let dir = if d.join(DB).is_file() { d } else { place::inside(&d) };
                            self.manager.locate(dir);
                        }
                    }
                    if primary(ui, &with(icon::ARROW_CLOCKWISE, t!("重试原位置"))).clicked() {
                        let d = match place::find() {
                            Place::Ready(d) => d,
                            _ => missing,
                        };
                        match Store::existing(&d) {
                            Ok(s) => done = Some(s),
                            Err(e) => self.error = Some(format!("{e:#}")),
                        }
                    }
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    #[cfg(target_os = "macos")]
                    if link(ui, icon::CLOCK_COUNTER_CLOCKWISE, t!("从备份恢复…")) {
                        self.manager.restore();
                    }
                    if link(ui, icon::FOLDER_PLUS, t!("另建空资料库…")) {
                        if let Some(d) = rfd::FileDialog::new().pick_folder() {
                            self.manager.new_library(place::inside(&d), self.prefs.clone());
                        }
                    }
                });
            } else {
                ui.label(strong(t!("欢迎使用财务系统"), 24.));
                ui.label(muted(t!("先设定这台电脑 的使用偏好，之后可随时更改。")));
                ui.add_space(8.);
                if appearance(ui, &mut self.prefs) {
                    self.prefs.apply(ctx);
                }
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    ui.label(strong(t!("资料存放位置"), 14.));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if link(ui, icon::PENCIL_SIMPLE, t!("更改位置…")) {
                            if let Some(d) = rfd::FileDialog::new().set_title(t!("选择存放位置")).pick_folder() {
                                self.dir = Some(if d.join(DB).is_file() { d } else { place::inside(&d) });
                                self.error = None;
                            }
                        }
                    });
                });
                let custom = self.dir != place::default_dir();
                if let Some(dir) = self.dir.as_ref() {
                    location_box(
                        ui,
                        dir,
                        if custom { t!("自定义位置") } else { t!("系统默认位置") },
                        if custom { None } else { Some(t!("推荐")) },
                    );
                    if place::looks_synced(dir) {
                        notice(ui, t!("不能放在云盘里，请选择仅本人使用的本机文件夹。"), pal().red, pal().red_soft);
                    }
                }
                if custom {
                    ui.label(muted(t!("默认目录会保留位置记录 location.txt。")));
                    if link(ui, icon::ARROW_CLOCKWISE, t!("用默认位置")) {
                        self.dir = place::default_dir();
                        self.error = None;
                    }
                } else {
                    ui.label(muted(t!("草稿、申请和凭证都保存在这里。导出时可以另选文件夹。")));
                }
                ui.add_space(8.);
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    #[cfg(target_os = "macos")]
                    if link(ui, icon::CLOCK_COUNTER_CLOCKWISE, t!("从备份恢复…")) {
                        self.manager.restore();
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let ready = self.dir.as_ref().filter(|d| !place::looks_synced(d));
                        let found = ready.is_some_and(|d| d.join(DB).exists());
                        let label = if found {
                            t!("使用已有资料…").to_owned()
                        } else {
                            t!("  开始使用   {} ", icon::ARROW_RIGHT)
                        };
                        if ui.add_enabled_ui(ready.is_some(), |ui| primary(ui, &label)).inner.clicked() {
                            let dir = ready.unwrap();
                            if found {
                                self.manager.locate(dir.clone());
                            } else {
                                match begin(dir, &self.prefs) {
                                    Ok(s) => done = Some(s),
                                    Err(e) => self.error = Some(format!("{e:#}")),
                                }
                            }
                        }
                    });
                });
            }
            if let Some(e) = &self.error {
                notice(ui, e, pal().red, pal().red_soft);
            }
        });
        if let Some(s) = self.manager.dialog(ctx, None) {
            done = Some(s);
        }
        done
    }
}
