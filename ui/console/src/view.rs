//! 工作台使用固定侧栏和一个可滚动的内容区。业务状态不依赖主题、窗口尺寸或页面布局。
mod font;
mod ocr;
mod preview;
mod translate;
use crate::{
    design::*,
    icons::Icon,
    settings::{
        self, Appearance, ImageFormat, MAX_RENDER_PIXELS, MIN_RENDER_PIXELS, NAMES, RenderPixels,
        Settings,
    },
};
use babry::{
    config::{self, NiriBorderWidth, OcrAfterCopy, ToolSizeConfig},
    daemon,
    theme::{self, ThemeInfo},
};
use gpui::{
    App, Context, Div, FocusHandle, KeyBinding, MouseButton, PathPromptOptions, Window, actions,
    div, prelude::*, px, rgb,
};
use std::{cell::RefCell, ffi::OsString, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    General,
    Brushes,
    Ocr,
    Translate,
}
impl Page {
    fn title(self) -> &'static str {
        match self {
            Self::Home => "截图",
            Self::General => "常规设置",
            Self::Brushes => "标注工具",
            Self::Ocr => "文字识别",
            Self::Translate => "文本翻译",
        }
    }
    fn icon(self) -> Icon {
        match self {
            Self::Home => Icon::Capture,
            Self::General => Icon::Settings,
            Self::Brushes => Icon::Pencil,
            Self::Ocr => Icon::Ocr,
            Self::Translate => Icon::Translate,
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::Home => "nav-capture",
            Self::General => "nav-general",
            Self::Brushes => "nav-tools",
            Self::Ocr => "nav-ocr",
            Self::Translate => "nav-translate",
        }
    }
}
pub type Launch = Rc<RefCell<Option<Vec<OsString>>>>;
#[derive(Clone, Copy)]
enum Field {
    Default,
    Min,
    Max,
}
impl Field {
    fn apply(self, r: &mut ToolSizeConfig, step: i32, ceiling: u32) {
        match self {
            Self::Default => r.default = r.clamp(r.default.saturating_add_signed(step)),
            Self::Min => {
                r.min = r.min.saturating_add_signed(step).clamp(1, r.max);
                r.default = r.clamp(r.default);
            }
            Self::Max => {
                r.max = r.max.saturating_add_signed(step).clamp(r.min, ceiling);
                r.default = r.clamp(r.default);
            }
        }
    }
}
pub struct Center {
    page: Page,
    model: Result<Settings, String>,
    themes: Vec<ThemeInfo>,
    theme_dropdown_open: bool,
    manager: ocr::Manager,
    translate_mgr: translate::TranslateManager,
    font: font::FontPicker,
    system_en_font: Option<String>,
    focus: FocusHandle,
    launch: Launch,
    status: String,
    error: bool,
    tool: usize,
    preview: preview::Preview,
    daemon: (String, bool),
}
actions!(babry_center, [Next, Prev, Close, Save, Preferences]);
pub fn bindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", Next, None),
        KeyBinding::new("shift-tab", Prev, None),
        KeyBinding::new("escape", Close, None),
        KeyBinding::new("ctrl-w", Close, None),
        KeyBinding::new("ctrl-s", Save, None),
        KeyBinding::new("ctrl-,", Preferences, None),
    ]);
}
fn load() -> Result<Settings, String> {
    Settings::load(config::default_config_path().ok_or("没有 XDG_CONFIG_HOME 或 HOME")?)
}
fn daemon_state() -> (String, bool) {
    match daemon::send(&daemon::Request::Status) {
        Ok(Some(r)) => (r.message, r.ok),
        Ok(None) => ("按需运行".into(), false),
        Err(e) => (e, false),
    }
}
fn should_show_theme_switcher(themes: &[ThemeInfo]) -> bool {
    themes.len() >= 2
}

// 配置文件允许使用快捷选项之外的毫秒数。只补显原值，不改变选项和选择状态。
fn timeout_label(title: &'static str, value: u64, choices: &[(&str, &str, u64)], t: Theme) -> Div {
    if choices.iter().any(|&(_, _, ms)| ms == value) {
        label(title, t)
    } else {
        desc(title, format!("当前为 {value} 毫秒"), t)
    }
}

fn render_pixels_hint(current: RenderPixels, effective: Option<u64>, x11: bool) -> String {
    if x11 {
        return "仅适用于 Wayland，当前使用 X11".into();
    }
    match current {
        // 首帧可能还没有输出尺寸，此时不把兜底值当成当前显示器的上限。
        RenderPixels::Auto => match effective {
            Some(n) => format!("按显示器调整，上限约 {}像素", format_px(n)),
            None => "按显示器分辨率自动调整".into(),
        },
        RenderPixels::Manual(n) => {
            let mib = (n as f64 * 8.0 / (1024.0 * 1024.0)).round() as u64;
            format!("超限时降低清晰度，双缓冲约 {mib} MiB")
        }
    }
}

fn format_px(n: u64) -> String {
    let tenths = (n + 500) / 1000;
    if tenths.is_multiple_of(10) {
        format!("{} 万", tenths / 10)
    } else {
        format!("{}.{} 万", tenths / 10, tenths % 10)
    }
}

// 窄窗下将一组操作按钮移到说明下方，保留引擎名称和服务地址的阅读空间。
fn engine_row(info: Div) -> Div {
    list_row()
        .py(px(9.))
        .gap(px(6.))
        .flex_wrap()
        .justify_end()
        .child(info.flex_1().min_w(px(158.)))
}

fn ocr_hint(p: &Settings) -> String {
    let Some(engine) = p.draft.catalog.selected() else {
        return "请先安装或选择识别引擎".into();
    };
    if p.translate_enabled_in_draft() {
        format!("{} · 关闭 OCR 也会停用翻译", engine.name)
    } else if !p.ocr_enabled_in_draft()
        && p.draft.translate_catalog.active.is_some()
        && p.draft.translate_enabled == Some(false)
    {
        format!(
            "{} · 翻译已停用，重新启用 OCR 后需手动开启翻译",
            engine.name
        )
    } else {
        engine.name.clone()
    }
}

impl Center {
    pub fn new(page: Page, launch: Launch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        cx.observe_window_activation(window, |s, w, cx| {
            if !w.is_window_active() {
                s.preview.clear();
                cx.notify();
            }
        })
        .detach();
        Self {
            page,
            launch,
            focus,
            model: load(),
            themes: theme::list_themes(),
            theme_dropdown_open: false,
            manager: ocr::Manager::default(),
            translate_mgr: translate::TranslateManager::default(),
            font: font::FontPicker::default(),
            system_en_font: babry::font::default_en_family(),
            status: String::new(),
            error: false,
            tool: 0,
            preview: preview::Preview::default(),
            daemon: daemon_state(),
        }
    }
    pub fn can_leave(&mut self, cx: &mut Context<Self>) -> bool {
        if self.manager.busy || self.translate_mgr.busy {
            self.status = "请等待后台操作完成".into();
            cx.notify();
            return false;
        }
        if self.model.as_ref().is_ok_and(Settings::dirty) {
            if self.page == Page::Home {
                self.page = Page::General;
            }
            self.status = "请先保存或撤销更改".into();
            self.error = true;
            cx.notify();
            false
        } else {
            true
        }
    }
    pub fn switch(&mut self, page: Page, cx: &mut Context<Self>) {
        self.manager.confirm = None;
        self.manager.picker = None;
        self.translate_mgr.confirm = None;
        self.theme_dropdown_open = false;
        self.font.close();
        self.page = page;
        if page == Page::General {
            self.themes = theme::list_themes();
        }
        if page == Page::Ocr {
            self.watch_worker(cx);
        }
        if page == Page::Translate {
            self.watch_translate_worker(cx);
        }
        self.preview.clear();
        if page == Page::Home {
            self.daemon = daemon_state();
        }
        self.changed(cx);
    }
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.error = false;
        self.status.clear();
        cx.notify();
    }
    fn save(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.manager.busy || self.translate_mgr.busy {
            return;
        }
        let old = self.model.as_ref().ok().and_then(Settings::active_worker);
        let old_tr = self
            .model
            .as_ref()
            .ok()
            .and_then(Settings::active_translate_worker);
        let old_theme = self
            .model
            .as_ref()
            .ok()
            .map(|p| p.draft.theme.clone());
        let result = match &mut self.model {
            Ok(p) => p.save(),
            Err(e) => Err(e.clone()),
        };
        self.error = result.is_err();
        self.status = result.map_or_else(|e| e, |()| "已保存".into());
        if !self.error {
            self.theme_dropdown_open = false;
            self.sync_worker(old, false, cx);
            self.sync_translate_worker(old_tr, false, cx);
            if let Some(theme_id) = old_theme {
                if self.console_needs_handoff(&theme_id) {
                    self.launch.replace(Some(vec!["--settings".into()]));
                    cx.quit();
                    return;
                }
                let want_sharp = cfg!(feature = "snipaste") || theme_id == "snipaste";
                if is_sharp() != want_sharp {
                    set_sharp(want_sharp);
                    w.set_window_title(if want_sharp {
                        "Babry · Snipaste 经典"
                    } else {
                        "Babry"
                    });
                }
            }
        }
        w.focus(&self.focus);
        cx.notify();
    }
    fn console_needs_handoff(&self, theme_id: &str) -> bool {
        let Ok(target) = theme::resolve_console_exe(theme_id) else {
            return false;
        };
        let Ok(current) = std::env::current_exe() else {
            return false;
        };
        let target_canon = std::fs::canonicalize(&target).unwrap_or(target);
        let current_canon = std::fs::canonicalize(&current).unwrap_or(current);
        target_canon != current_canon
    }
    fn theme(&self, w: &Window) -> Theme {
        match self.model.as_ref().map(|p| p.draft.appearance) {
            Ok(Appearance::Light) => Theme::light(),
            Ok(Appearance::Dark) => Theme::dark(),
            _ => Theme::system(w.appearance()),
        }
    }
    fn ui_font(&self) -> gpui::Font {
        let en = self
            .model
            .as_ref()
            .ok()
            .and_then(|p| p.draft.font.en.clone())
            .or_else(|| self.system_en_font.clone())
            .unwrap_or_else(|| "sans-serif".into());
        let mut f = gpui::font(en);
        if let Some(zh) = self.model.as_ref().ok().and_then(|p| p.draft.font.zh.clone()) {
            f.fallbacks = Some(gpui::FontFallbacks::from_fonts(vec![zh]));
        }
        f
    }
    fn launch(&mut self, args: Vec<OsString>, cx: &mut Context<Self>) {
        if self.can_leave(cx) {
            self.launch.replace(Some(args));
            cx.quit();
        }
    }
    fn choose(&mut self, dir: bool, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: !dir,
            directories: dir,
            multiple: false,
            prompt: Some(
                if dir {
                    "使用此目录"
                } else {
                    "编辑图片"
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let result = match paths.await {
                Ok(Ok(Some(mut p))) => Ok(p.pop()),
                Ok(Ok(None)) => Ok(None),
                Ok(Err(e)) => Err(e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            let _ = this.update(cx, |s, cx| {
                match result {
                    Ok(Some(path)) if dir => match path.into_os_string().into_string() {
                        Ok(dir) => {
                            if let Ok(p) = &mut s.model {
                                p.draft.dir = Some(dir);
                            }
                            s.changed(cx);
                        }
                        Err(_) => {
                            s.status = "保存路径必须是 UTF-8 字符串".into();
                            s.error = true;
                        }
                    },
                    Ok(Some(path)) => s.launch(vec!["--edit".into(), path.into_os_string()], cx),
                    Ok(None) => (),
                    Err(e) => {
                        s.status = format!("无法打开文件选择器：{e}");
                        s.error = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn sidebar(&self, l: Layout, t: Theme, cx: &Context<Self>) -> Div {
        let nav = |page: Page| {
            let on = self.page == page;
            hot(page.id(), t)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .h(px(32.))
                .px(px(10.))
                .rounded(rad_pill())
                .when(on && !is_sharp(), |s| s.bg(rgb(t.tint)))
                .when(on && is_sharp(), |s| {
                    s.bg(rgb(t.tint)).border_l_2().border_color(rgb(t.accent))
                })
                .when(!on, |s| s.hover(move |s| s.bg(rgb(t.hover))))
                .child(page.icon().draw(16., if on { t.on_tint } else { t.muted }))
                .child(if on {
                    strong(page.title(), 13., t.on_tint)
                } else {
                    text(page.title(), 13., t.ink)
                })
                .on_click(cx.listener(move |s, _, _, cx| s.switch(page, cx)))
        };
        let group_name = |s| text(s, 11.5, t.muted).px(px(10.)).mb(px(4.));
        col()
            .flex_none()
            .h_full()
            .w(px(l.rail))
            .bg(rgb(t.rail))
            .border_r_1()
            .border_color(rgb(t.line))
            .px(px(8.))
            .pt(px(8.))
            .child(
                row()
                    .flex_none()
                    .h(px(24.))
                    .px(px(6.))
                    .gap(px(5.))
                    .mb(px(6.))
                    .child(
                        gpui::img(gpui::ImageSource::Resource(gpui::Resource::Embedded(
                            crate::icons::LOGO.into(),
                        )))
                        .size(px(24.))
                        .flex_none(),
                    )
                    .child(strong("Babry", 16., t.ink)),
            )
            .child(nav(Page::Home))
            .child(div().h(px(16.)).flex_none())
            .child(group_name("偏好设置"))
            .child(nav(Page::General))
            .child(nav(Page::Brushes))
            .child(nav(Page::Ocr))
            .child(nav(Page::Translate))
            .child(div().flex_1())
            .child(div().h(px(1.)).bg(rgb(t.line)))
            .child(
                row()
                    .flex_none()
                    .h(px(36.))
                    .gap(px(6.))
                    .px(px(5.))
                    .child(
                        div()
                            .flex_none()
                            .size(px(7.))
                            .rounded(rad_pill())
                            .bg(rgb(if self.daemon.1 { t.green } else { t.muted })),
                    )
                    .child(
                        text(
                            self.daemon.0.clone(),
                            11.,
                            if self.daemon.1 { t.green } else { t.muted },
                        )
                        .min_w_0()
                        .flex_1()
                        .truncate(),
                    )
                    .child(icon_button(
                        "refresh",
                        Icon::Reload,
                        t,
                        cx.listener(|s, _, _, cx| {
                            s.daemon = daemon_state();
                            cx.notify();
                        }),
                    )),
            )
    }
    fn header(&self, l: Layout, t: Theme, cx: &Context<Self>) -> Div {
        row()
            .flex_none()
            .h(px(62.))
            .px(px(l.inset))
            .justify_between()
            .child(
                col()
                    .flex_1()
                    .child(strong(self.page.title(), 20., t.ink))
                    .child(text(
                        match self.page {
                            Page::Home => "截取屏幕、标注图片或创建贴图",
                            Page::General => "管理界面外观、字体、保存位置和截图选项",
                            Page::Brushes => "悬停在滑块手柄上可预览，拖动可调整默认值",
                            Page::Ocr => "安装和管理 OCR 引擎，设置识别结果的复制方式",
                            Page::Translate => "选择本地或联网引擎，翻译识别出的文字",
                        },
                        12.,
                        t.muted,
                    ))
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move()),
            )
            .child(
                icon_button(
                    "close",
                    Icon::Close,
                    t,
                    cx.listener(|s, _, _, cx| {
                        if s.can_leave(cx) {
                            cx.quit();
                        }
                    }),
                )
                .rounded(rad_pill())
                .bg(rgb(t.control)),
            )
    }
    fn home(&self, t: Theme, cx: &Context<Self>) -> Div {
        let action = |id: &'static str,
                      icon: Icon,
                      bg: u32,
                      fg: u32,
                      title: &'static str,
                      hint: &'static str,
                      f: fn(&mut Self, &mut Context<Self>)| {
            hot(id, t)
                .flex()
                .flex_none()
                .items_center()
                .min_h(px(48.))
                .gap(px(10.))
                .px(px(12.))
                .hover(move |s| s.bg(rgb(t.hover)))
                .child(tile_tinted(icon, bg, fg))
                .child(desc(title, hint, t))
                .child(Icon::Chevron.draw(13., t.muted))
                .on_click(cx.listener(move |s, _, _, cx| f(s, cx)))
        };
        col()
            .gap(px(14.))
            .child(section(
                "新建截图",
                group(t)
                    .child(action(
                        "region",
                        Icon::Capture,
                        t.tint,
                        t.on_tint,
                        "区域截图",
                        "智能选区或手动框选",
                        |s, cx| s.launch(vec!["--region".into()], cx),
                    ))
                    .child(divider(t))
                    .child(action(
                        "screen",
                        Icon::Display,
                        t.green_tint,
                        t.on_green_tint,
                        "全屏截图",
                        "截取当前显示器",
                        |s, cx| s.launch(vec!["--screen".into()], cx),
                    )),
                t,
            ))
            .child(section(
                "已有内容",
                group(t)
                    .child(action(
                        "edit",
                        Icon::Picture,
                        t.pink_tint,
                        t.on_pink_tint,
                        "打开图片…",
                        "打开已有图片进行标注",
                        |s, cx| s.choose(false, cx),
                    ))
                    .child(divider(t))
                    .child(action(
                        "pin",
                        Icon::Paste,
                        t.tint,
                        t.on_tint,
                        "剪贴板贴图",
                        "将剪贴板中的图片或文字贴到桌面",
                        |s, cx| s.launch(vec!["--pin-clipboard".into()], cx),
                    )),
                t,
            ))
    }
    fn theme_row(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        let current_id = p.draft.theme.as_str();
        let current_label = self
            .themes
            .iter()
            .find(|item| item.id == current_id)
            .map(|item| item.name.clone())
            .unwrap_or_else(|| format!("{current_id}（未安装）"));
        let open = self.theme_dropdown_open;
        let trigger = hot("theme-dropdown-trigger", t)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(28.))
            .px(px(11.))
            .rounded(rad(8.))
            .bg(rgb(t.surface))
            .border_1()
            .border_color(rgb(if open { t.accent } else { t.line }))
            .hover(move |s| s.bg(rgb(t.hover)))
            .child(text(current_label, 12., t.ink))
            .child(Icon::Chevron.draw(12., t.muted))
            .on_click(cx.listener(|s, _, _, cx| {
                s.font.close();
                s.theme_dropdown_open = !s.theme_dropdown_open;
                cx.notify();
            }));
        let header = list_row()
            .child(tile_tinted(Icon::Settings, t.tint, t.on_tint))
            .child(desc(
                "界面主题",
                "保存后应用主题，部分主题仅更改截图工具栏",
                t,
            ))
            .child(trigger);
        col().child(header).when(open, |d| {
            let menu = col()
                .mx(px(12.))
                .mb(px(10.))
                .p(px(6.))
                .gap(px(2.))
                .rounded(rad(10.))
                .bg(rgb(t.surface))
                .border_1()
                .border_color(rgb(t.line))
                .children(self.themes.iter().enumerate().map(|(idx, item)| {
                    let selected = item.id == current_id;
                    let theme_id = item.id.clone();
                    let label = item.name.clone();
                    let subtitle = item.description.clone().unwrap_or_else(|| item.id.clone());
                    hot(format!("theme-option-{idx}"), t)
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(rad(7.))
                        .when(selected, |s| s.bg(rgb(t.tint)))
                        .when(!selected, |s| s.hover(move |s| s.bg(rgb(t.hover))))
                        .child(
                            col()
                                .min_w_0()
                                .flex_1()
                                .child(text(
                                    label,
                                    12.5,
                                    if selected { t.on_tint } else { t.ink },
                                ))
                                .child(text(
                                    subtitle,
                                    10.5,
                                    if selected { t.on_tint } else { t.muted },
                                )),
                        )
                        .when(selected, |r| {
                            r.child(text("已选", 11., t.on_tint).flex_none())
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Ok(model) = &mut s.model {
                                model.draft.theme = theme_id.clone();
                            }
                            s.theme_dropdown_open = false;
                            s.changed(cx);
                        }))
                }));
            d.child(menu)
        })
    }
    fn general(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        let options = [
            ("theme-system", "跟随系统", Appearance::System),
            ("theme-light", "浅色", Appearance::Light),
            ("theme-dark", "深色", Appearance::Dark),
        ];
        let appearance = list_row()
            .child(tile(Icon::Sun, t))
            .child(desc(
                "界面外观",
                "工作台即时预览，保存后应用到截图工具栏",
                t,
            ))
            .child(
                cluster(t).children(options.into_iter().map(|(id, name, a)| {
                    segment(
                        id,
                        name,
                        p.draft.appearance == a,
                        t,
                        cx.listener(move |s, _, _, cx| {
                            if let Ok(p) = &mut s.model {
                                p.draft.appearance = a;
                            }
                            s.changed(cx);
                        }),
                    )
                })),
            );
        let folder = list_row()
            .child(tile_tinted(Icon::Folder, t.green_tint, t.on_green_tint))
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .child(text("保存位置", 13., t.ink))
                    .child(
                        text(
                            p.draft.dir.clone().unwrap_or_else(|| "系统图片目录".into()),
                            11.5,
                            t.muted,
                        )
                        .truncate(),
                    ),
            )
            .when(p.draft.dir.is_some(), |r| {
                r.child(button(
                    "dir-reset",
                    "恢复默认",
                    false,
                    t,
                    cx.listener(|s, _, _, cx| {
                        if let Ok(p) = &mut s.model {
                            p.draft.dir = None;
                        }
                        s.changed(cx);
                    }),
                ))
            })
            .child(button(
                "dir-pick",
                "选择目录…",
                false,
                t,
                cx.listener(|s, _, _, cx| s.choose(true, cx)),
            ));
        let (auto, width) = match p.draft.niri.border_width {
            NiriBorderWidth::Auto => (true, 0.),
            NiriBorderWidth::LogicalPx(v) => (false, v),
        };
        let bw = |s: &mut Self, v, cx: &mut Context<Self>| {
            if let Ok(p) = &mut s.model {
                p.draft.niri.border_width = v;
            }
            s.changed(cx);
        };
        let border = group(t)
            .child(
                list_row()
                    .child(desc(
                        "吸附窗口时优先包含边框",
                        "滚动鼠标滚轮可切换选区范围",
                        t,
                    ))
                    .child(toggle(
                        "border",
                        p.draft.niri.include_border,
                        t,
                        cx.listener(|s, _, _, cx| {
                            if let Ok(p) = &mut s.model {
                                p.draft.niri.include_border = !p.draft.niri.include_border;
                            }
                            s.changed(cx);
                        }),
                    )),
            )
            .child(divider(t))
            .child(
                list_row()
                    .child(desc(
                        "外扩边框宽度",
                        if auto {
                            "参考 niri 的焦点环宽度"
                        } else {
                            "单位为逻辑像素，设为 0 时不外扩"
                        },
                        t,
                    ))
                    .when(!auto, |r| {
                        r.child(icon_button(
                            "bw-less",
                            Icon::Minus,
                            t,
                            cx.listener(move |s, _, _, cx| {
                                bw(s, NiriBorderWidth::LogicalPx((width - 0.5).max(0.)), cx)
                            }),
                        ))
                        .child(text(format!("{width} px"), 12., t.ink))
                        .child(icon_button(
                            "bw-more",
                            Icon::Plus,
                            t,
                            cx.listener(move |s, _, _, cx| {
                                bw(s, NiriBorderWidth::LogicalPx(width + 0.5), cx)
                            }),
                        ))
                    })
                    .child(
                        cluster(t)
                            .child(segment(
                                "bw-auto",
                                "自动",
                                auto,
                                t,
                                cx.listener(move |s, _, _, cx| bw(s, NiriBorderWidth::Auto, cx)),
                            ))
                            .child(segment(
                                "bw-custom",
                                "手动",
                                !auto,
                                t,
                                cx.listener(move |s, _, _, cx| {
                                    bw(s, NiriBorderWidth::LogicalPx(width), cx)
                                }),
                            )),
                    ),
            );
        let format_options = [
            ("fmt-png", "PNG", ImageFormat::Png),
            ("fmt-jxl", "JXL", ImageFormat::Jxl),
            ("fmt-jpg", "JPG", ImageFormat::Jpg),
        ];
        let save_format = list_row()
            .child(tile(Icon::Picture, t))
            .child(desc(
                "保存格式",
                match p.draft.save_format {
                    ImageFormat::Png => "保存截图和贴图时使用 PNG",
                    ImageFormat::Jxl => "保存需要 cjxl 或 ImageMagick",
                    ImageFormat::Jpg => "保存需要 cjpeg 或 ImageMagick",
                },
                t,
            ))
            .child(
                cluster(t).children(format_options.into_iter().map(|(id, name, fmt)| {
                    segment(
                        id,
                        name,
                        p.draft.save_format == fmt,
                        t,
                        cx.listener(move |s, _, _, cx| {
                            if let Ok(p) = &mut s.model {
                                p.draft.save_format = fmt;
                            }
                            s.changed(cx);
                        }),
                    )
                })),
            );
        let appearance_group = group(t)
            .child(appearance)
            .when(should_show_theme_switcher(&self.themes), |g| {
                g.child(divider(t)).child(self.theme_row(p, t, cx))
            })
            .child(divider(t))
            .child(self.render_pixels_row(p, t, cx))
            .child(divider(t))
            .child(folder)
            .child(divider(t))
            .child(save_format);
        col()
            .gap(px(13.))
            .child(section("外观与存储", appearance_group, t))
            .when(
                std::env::var_os("BABRY_SAVE_DIR").is_some_and(|v| !v.is_empty()),
                |d| d.child(text("BABRY_SAVE_DIR 优先于此设置", 11.5, t.warn)),
            )
            .child(self.font_section(p, t, cx))
            .child(section("智能选区 · niri", border, t))
            .child(section(
                Page::Ocr.title(),
                group(t)
                    .child(self.ocr_autostart_row(p, t, cx))
                    .child(divider(t))
                    .child(self.ocr_rows(p, t, cx)),
                t,
            ))
            .child(section(
                Page::Translate.title(),
                group(t)
                    .child(self.translate_autostart_row(p, t, cx))
                    .child(divider(t))
                    .child(self.translate_rows(p, t, cx)),
                t,
            ))
    }
    fn render_pixels_row(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        const STEP: u64 = 500_000;
        let current = p.draft.render_pixels;
        let is_auto = matches!(current, RenderPixels::Auto);
        let effective = gpui::wayland_software_effective_pixels();
        let hint = render_pixels_hint(
            current,
            gpui::wayland_software_output_pixels().map(|_| effective),
            babry::clipboard::x11_session(),
        );
        let set_pixels = |s: &mut Self, v: RenderPixels, cx: &mut Context<Self>| {
            if let Ok(p) = &mut s.model {
                p.draft.render_pixels = v;
            }
            gpui::set_wayland_software_pixel_limit(v.manual_option());
            s.changed(cx);
        };
        let manual_val = match current {
            RenderPixels::Manual(n) => n,
            RenderPixels::Auto => effective,
        };
        let initial_manual = ((effective.saturating_add(STEP / 2) / STEP) * STEP)
            .clamp(MIN_RENDER_PIXELS, MAX_RENDER_PIXELS)
            .max(2_500_000);
        // 窄窗下让调节按钮作为一组换行，避免标题和说明被挤成单字列。
        let controls = row()
            .min_w_0()
            .flex_wrap()
            .justify_end()
            .gap(px(8.))
            .when(!is_auto, |controls| {
                let stepper = row()
                    .flex_none()
                    .gap(px(8.))
                    .child(icon_button(
                        "rp-less",
                        Icon::Minus,
                        t,
                        cx.listener(move |s, _, _, cx| {
                            let next = manual_val.saturating_sub(STEP).max(MIN_RENDER_PIXELS);
                            set_pixels(s, RenderPixels::Manual(next), cx);
                        }),
                    ))
                    .child(text(format_px(manual_val), 12., t.ink))
                    .child(icon_button(
                        "rp-more",
                        Icon::Plus,
                        t,
                        cx.listener(move |s, _, _, cx| {
                            let next = manual_val.saturating_add(STEP).min(MAX_RENDER_PIXELS);
                            set_pixels(s, RenderPixels::Manual(next), cx);
                        }),
                    ));
                controls.child(stepper)
            })
            .child(
                cluster(t)
                    .child(segment(
                        "rp-auto",
                        "自动",
                        is_auto,
                        t,
                        cx.listener(move |s, _, _, cx| set_pixels(s, RenderPixels::Auto, cx)),
                    ))
                    .child(segment(
                        "rp-manual",
                        "手动",
                        !is_auto,
                        t,
                        cx.listener(move |s, _, _, cx| {
                            set_pixels(s, RenderPixels::Manual(initial_manual), cx)
                        }),
                    )),
            );
        list_row()
            .child(tile(Icon::Display, t))
            .child(desc("工作台渲染像素上限", hint, t).min_w(px(138.)))
            .child(controls)
    }
    fn ocr_autostart_row(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        let hint = match p.draft.catalog.selected() {
            None => "选择并启用引擎后生效",
            Some(_) if p.draft.ocr_enabled == Some(false) => "启用 OCR 后生效",
            Some(profile)
                if profile.engine.is_none() && p.worker.is_none() && !p.worker_pending() =>
            {
                "自定义引擎需在配置中填写启停命令"
            }
            Some(_) => "保存后，下次启动 Babry 时生效",
        };
        list_row()
            .child(desc("OCR 后台随 Babry 启动", hint, t))
            .child(toggle(
                "ocr-autostart",
                p.draft.autostart,
                t,
                cx.listener(|s, _, _, cx| {
                    if let Ok(p) = &mut s.model {
                        p.draft.autostart = !p.draft.autostart;
                    }
                    s.changed(cx);
                }),
            ))
    }
    fn ocr_rows(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        let ocr = list_row()
            .child(tile_tinted(Icon::Ocr, t.pink_tint, t.on_pink_tint))
            .child(desc("启用 OCR", ocr_hint(p), t))
            .map(|r| {
                if p.draft.catalog.active.is_some() {
                    r.child(toggle(
                        "ocr",
                        p.draft.ocr_enabled.unwrap_or(true),
                        t,
                        cx.listener(|s, _, _, cx| {
                            if let Ok(p) = &mut s.model {
                                let next = !p.draft.ocr_enabled.unwrap_or(true);
                                p.draft.ocr_enabled = Some(next);
                                if !next && p.draft.translate_catalog.active.is_some() {
                                    p.draft.translate_enabled = Some(false);
                                }
                            }
                            s.changed(cx);
                        }),
                    ))
                } else {
                    r.child(text("未启用", 12., t.muted))
                }
            });
        col().child(ocr).child(divider(t)).child(
            list_row().child(label("复制后行为", t)).child(
                cluster(t).children(
                    [
                        ("keep", "保留结果", OcrAfterCopy::Keep),
                        ("close-ocr", "关闭编辑器", OcrAfterCopy::Close),
                    ]
                    .into_iter()
                    .map(|(id, name, v)| {
                        segment(
                            id,
                            name,
                            p.draft.after_copy == v,
                            t,
                            cx.listener(move |s, _, _, cx| {
                                if let Ok(p) = &mut s.model {
                                    p.draft.after_copy = v;
                                }
                                s.changed(cx);
                            }),
                        )
                    }),
                ),
            ),
        )
    }
    fn adjust(
        &mut self,
        field: Field,
        step: i32,
        source: preview::Adjustment,
        cx: &mut Context<Self>,
    ) {
        let key = NAMES[self.tool].0;
        if let Ok(p) = &mut self.model {
            let r = settings::range(&mut p.draft.tools, key);
            let old_default = r.default;
            field.apply(
                r,
                step,
                if matches!(key, "blur_strength" | "mosaic_strength") {
                    64
                } else {
                    1024
                },
            );
            if matches!(field, Field::Default) || r.default != old_default {
                self.preview.adjust(source, cx);
            }
        }
        self.changed(cx);
    }
    fn stepper(
        &self,
        id: &'static str,
        field: Field,
        value: u32,
        t: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let part = |d, icon: Icon| {
            hot(format!("{id}-{d}"), t)
                .flex()
                .items_center()
                .justify_center()
                .w(px(24.))
                .h(px(22.))
                .rounded(rad(4.))
                .hover(move |s| s.bg(rgb(t.hover)))
                .child(icon.draw(12., t.ink))
                .on_click(cx.listener(move |s, _, _, cx| {
                    let source = match field {
                        Field::Default => preview::Adjustment::Stepper,
                        Field::Min | Field::Max => preview::Adjustment::Range,
                    };
                    s.adjust(field, d, source, cx)
                }))
        };
        cluster(t)
            .child(part(-1, Icon::Minus))
            .child(
                text(value.to_string(), 12., t.ink)
                    .min_w(px(32.))
                    .text_center(),
            )
            .child(part(1, Icon::Plus))
    }
    fn picker(&self, t: Theme, cx: &Context<Self>) -> Div {
        let sections: [(&str, u32, &[usize]); 4] = [
            ("笔迹", t.accent, &[0, 1, 13]),
            ("形状", t.accent, &[2, 3, 4, 5, 6]),
            ("标注", t.pink, &[7, 8]),
            ("隐私", t.green, &[9, 10, 11, 12]),
        ];
        let icons = [
            Icon::Pencil,
            Icon::Highlighter,
            Icon::Rectangle,
            Icon::Square,
            Icon::Circle,
            Icon::Line,
            Icon::Arrow,
            Icon::Type,
            Icon::Number,
            Icon::Mosaic,
            Icon::Level,
            Icon::Blur,
            Icon::Level,
            Icon::Eraser,
        ];
        col()
            .gap(px(5.))
            .children(sections.into_iter().map(|(name, chip_accent, items)| {
                row()
                    .px(px(12.))
                    .gap(px(6.))
                    .child(text(name.to_owned(), 11.5, t.muted).w(px(29.)))
                    .child(
                        row()
                            .flex_1()
                            .flex_wrap()
                            .gap(px(4.))
                            .children(items.iter().map(|&i| {
                                let (key, name) = NAMES[i];
                                hot(key, t)
                                    .flex()
                                    .h(px(24.))
                                    .gap(px(4.))
                                    .items_center()
                                    .flex_none()
                                    .px(px(8.))
                                    .rounded(rad_pill())
                                    .bg(rgb(if i == self.tool {
                                        chip_accent
                                    } else {
                                        t.control
                                    }))
                                    .when(i != self.tool, |s| s.hover(move |s| s.bg(rgb(t.hover))))
                                    .child(icons[i].draw(
                                        13.,
                                        if i == self.tool { t.on_accent } else { t.ink },
                                    ))
                                    .child(
                                        text(
                                            name,
                                            12.,
                                            if i == self.tool { t.on_accent } else { t.ink },
                                        )
                                        .whitespace_nowrap(),
                                    )
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.preview.clear();
                                        s.tool = i;
                                        s.changed(cx);
                                    }))
                            })),
                    )
            }))
    }
    fn brushes(&self, p: &Settings, t: Theme, cx: &Context<Self>) -> Div {
        let (key, _) = NAMES[self.tool];
        let mut tools = p.draft.tools;
        let r = *settings::range(&mut tools, key);
        let name = match key {
            "text" | "number" => "默认字号",
            "mosaic_strength" => "默认块大小",
            "blur_strength" => "默认强度",
            _ => "默认粗细",
        };
        let params = col()
            .child(list_row().child(label(name, t)).child(self.stepper(
                "default",
                Field::Default,
                r.default,
                t,
                cx,
            )))
            .child(col().px(px(11.)).pb(px(5.)).child(self.slider(r, t, cx)));
        col()
            .gap(px(9.))
            .child(card("选择工具", self.picker(t, cx), t))
            .child(card("默认参数与实时预览", params, t))
            .child(card(
                match key {
                    "mosaic_strength" => "可用范围 · 块大小（px）",
                    "blur_strength" => "可用范围 · 强度",
                    _ => "可用范围 · px",
                },
                col()
                    .child(list_row().child(label("最小值", t)).child(self.stepper(
                        "min",
                        Field::Min,
                        r.min,
                        t,
                        cx,
                    )))
                    .child(divider(t))
                    .child(list_row().child(label("最大值", t)).child(self.stepper(
                        "max",
                        Field::Max,
                        r.max,
                        t,
                        cx,
                    ))),
                t,
            ))
    }
    fn footer(&self, l: Layout, t: Theme, dirty: bool, cx: &Context<Self>) -> Div {
        let (msg, c) = if !self.status.is_empty() {
            (
                self.status.as_str(),
                if self.error {
                    t.warn
                } else if self.status == "已保存" {
                    t.green
                } else {
                    t.muted
                },
            )
        } else if self.model.is_err() {
            ("配置未载入", t.warn)
        } else if dirty {
            ("尚未保存", t.pink)
        } else {
            ("没有待保存的更改", t.muted)
        };
        row()
            .min_h(px(35.))
            .flex_none()
            .px(px(l.inset))
            .py(px(4.))
            .gap(px(6.))
            .border_t_1()
            .border_color(rgb(t.line))
            .child(text(msg.to_owned(), 11.5, c).min_w_0().flex_1())
            .child(button(
                "revert",
                if dirty {
                    "撤销更改"
                } else {
                    "重新载入"
                },
                false,
                t,
                cx.listener(|s, _, w, cx| {
                    if s.manager.busy || s.translate_mgr.busy {
                        return;
                    }
                    s.preview.clear();
                    s.manager.confirm = None;
                    s.manager.picker = None;
                    s.translate_mgr.confirm = None;
                    s.theme_dropdown_open = false;
                    s.font.close();
                    s.themes = theme::list_themes();
                    if let Ok(p) = &mut s.model
                        && p.dirty()
                    {
                        p.revert();
                        gpui::set_wayland_software_pixel_limit(
                            p.draft.render_pixels.manual_option(),
                        );
                        s.status = "已撤销更改".into();
                    } else {
                        s.model = load();
                        if let Ok(p) = &s.model {
                            gpui::set_wayland_software_pixel_limit(
                                p.draft.render_pixels.manual_option(),
                            );
                        }
                        s.status.clear();
                    }
                    s.error = false;
                    w.focus(&s.focus);
                    cx.notify();
                }),
            ))
            .map(|r| {
                if dirty {
                    r.child(button(
                        "save",
                        "保存更改",
                        true,
                        t,
                        cx.listener(|s, _, w, cx| s.save(w, cx)),
                    ))
                } else {
                    r.child(
                        row()
                            .flex_none()
                            .h(px(28.))
                            .px(px(13.))
                            .rounded(rad_pill())
                            .bg(rgb(t.control))
                            .child(text("保存更改", 12., t.muted)),
                    )
                }
            })
    }
}
impl Render for Center {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme(w);
        let l = Layout::new(f32::from(w.viewport_size().width));
        let dirty = self.model.as_ref().is_ok_and(Settings::dirty);
        let body = match (self.page, &self.model) {
            (Page::Home, _) => self.home(t, cx),
            (Page::General, Ok(p)) => self.general(p, t, cx),
            (Page::Brushes, Ok(p)) => self.brushes(p, t, cx),
            (Page::Ocr, Ok(p)) => self.ocr(p, t, cx),
            (Page::Translate, Ok(p)) => self.translate_page(p, t, cx),
            (_, Err(e)) => group(t)
                .p(px(11.))
                .gap_1()
                .child(strong("配置无法载入", 13., t.ink))
                .child(text(e.clone(), 12., t.warn))
                .child(text("原文件未修改，修复后请点「重新载入」", 12., t.muted)),
        };
        let content = col()
            .min_w_0()
            .flex_1()
            .h_full()
            .child(self.header(l, t, cx))
            .child(
                div()
                    .id(match self.page {
                        Page::Home => "home-body",
                        Page::General => "general-body",
                        Page::Brushes => "tools-body",
                        Page::Ocr => "ocr-body",
                        Page::Translate => "translate-body",
                    })
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(col().w_full().px(px(l.inset)).pb(px(14.)).child(body)),
            )
            .when(self.page != Page::Home, |d| {
                d.child(self.footer(l, t, dirty, cx))
            })
            .when(self.page == Page::Home && !self.status.is_empty(), |d| {
                d.child(
                    text(self.status.clone(), 12., t.warn)
                        .px(px(l.inset))
                        .py_1(),
                )
            });
        div()
            .flex()
            .flex_row()
            .id("window")
            .tab_group()
            .track_focus(&self.focus)
            .font(self.ui_font())
            .size_full()
            .bg(rgb(t.paper))
            .text_color(rgb(t.ink))
            .capture_key_down(cx.listener(|s, e: &gpui::KeyDownEvent, _, cx| {
                if s.handle_font_key(e, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_action(|_: &Next, w, _| w.focus_next())
            .on_action(|_: &Prev, w, _| w.focus_prev())
            .on_action(cx.listener(|s, _: &Preferences, _, cx| s.switch(Page::General, cx)))
            .on_action(cx.listener(|s, _: &Close, _, cx| {
                if s.theme_dropdown_open {
                    s.theme_dropdown_open = false;
                    cx.notify();
                    return;
                }
                if s.font.picker.is_some() {
                    s.close_font_picker(cx);
                    return;
                }
                if s.can_leave(cx) {
                    cx.quit();
                }
            }))
            .on_action(cx.listener(|s, _: &Save, w, cx| s.save(w, cx)))
            .child(self.sidebar(l, t, cx))
            .child(content)
            .children(self.preview_layer(w, t))
    }
}

#[cfg(test)]
mod tests {
    use super::{RenderPixels, Settings, ocr_hint, render_pixels_hint, should_show_theme_switcher};
    use babry::theme::ThemeInfo;

    #[test]
    fn pixel_limit_only_applies_to_wayland() {
        let manual = RenderPixels::Manual(4_000_000);
        for mode in [RenderPixels::Auto, manual] {
            let hint = render_pixels_hint(mode, Some(4_000_000), true);
            assert!(hint.contains("仅适用于 Wayland") && hint.contains("X11"));
        }
        assert!(!render_pixels_hint(RenderPixels::Auto, None, false).contains("万"));
        assert!(render_pixels_hint(RenderPixels::Auto, Some(3_760_128), false).contains("376 万"));
        assert!(render_pixels_hint(manual, None, false).contains("31 MiB"));
    }

    #[test]
    fn ocr_hint_follows_unsaved_changes_and_keeps_the_engine_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "[ocr]\ncommand = 'reader'\n[translate]\ncommand = 'cat'\n",
        )
        .unwrap();
        let mut p = Settings::load(path).unwrap();
        let name = p.draft.catalog.selected().unwrap().name.clone();
        assert!(ocr_hint(&p).contains(&name));
        assert!(ocr_hint(&p).contains("也会停用翻译"));
        p.draft.translate_enabled = Some(false);
        assert_eq!(ocr_hint(&p), name);
        p.draft.ocr_enabled = Some(false);
        assert!(ocr_hint(&p).contains("手动开启翻译"));
        p.revert();
        assert!(ocr_hint(&p).contains("也会停用翻译"));
        p.draft.catalog.active = None;
        assert_eq!(ocr_hint(&p), "请先安装或选择识别引擎");
    }

    fn dummy_theme(id: &str) -> ThemeInfo {
        ThemeInfo {
            id: id.into(),
            name: id.into(),
            description: None,
            hud_lib: None,
            console_bin: None,
            builtin: id == "default",
        }
    }

    #[test]
    fn theme_switcher_hidden_when_fewer_than_two_themes() {
        assert!(!should_show_theme_switcher(&[]));
        assert!(!should_show_theme_switcher(&[dummy_theme("default")]));
        assert!(should_show_theme_switcher(&[
            dummy_theme("default"),
            dummy_theme("flat"),
        ]));
    }
}
