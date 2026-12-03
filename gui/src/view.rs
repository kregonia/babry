//! 截图工作台。中央按钮只选择操作；退出 GPUI 后交给同目录的原生 Babry。
use crate::settings::{self, NAMES, Settings};
use babry::{
    config::{self, NiriBorderWidth},
    daemon,
};
use gpui::{
    App, ClickEvent, Context, Div, FocusHandle, KeyBinding, MouseButton, PathPromptOptions,
    SharedString, Stateful, Window, actions, div, prelude::*, px, rgb,
};
use std::{cell::RefCell, ffi::OsString, rc::Rc};

const BG: u32 = 0xf4f6fb;
const INK: u32 = 0x18223a;
const MUTED: u32 = 0x516078;
const ACCENT: u32 = 0x594acd;
const EDGE: u32 = 0xd7ddec;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    General,
    Brushes,
}
pub type Launch = Rc<RefCell<Option<Vec<OsString>>>>;

pub struct Center {
    pub page: Page,
    model: Result<Settings, String>,
    focus: FocusHandle,
    launch: Launch,
    status: String,
    tool: usize,
    daemon: String,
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
fn daemon_state() -> String {
    match daemon::send(&daemon::Request::Status) {
        Ok(Some(r)) => r.message,
        Ok(None) => "后台未运行 · 使用时启动截图进程".into(),
        Err(e) => e,
    }
}
fn label(s: impl Into<SharedString>, size: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(s.into())
}
fn row() -> Div {
    div().flex().flex_row().items_center().gap_2()
}
fn col() -> Div {
    div().flex().flex_col().gap_2()
}
fn card() -> Div {
    col()
        .flex_none()
        .rounded_lg()
        .border_1()
        .border_color(rgb(EDGE))
        .bg(rgb(0xffffff))
        .p_4()
}
fn interactive(id: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id.into())
        .tab_index(0)
        .cursor_pointer()
        .rounded_md()
        .border_1()
        .border_color(rgb(EDGE))
        .focus(|s| s.border_color(rgb(0x9a80fa)))
        .active(|s| s.opacity(0.83))
}
fn button(
    title: impl Into<SharedString>,
    id: impl Into<SharedString>,
    primary: bool,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    interactive(id)
        .flex_none()
        .flex()
        .justify_center()
        .items_center()
        .px_3()
        .py_1()
        .min_h(px(32.))
        .text_size(px(13.))
        .map(|s| {
            if primary {
                s.bg(rgb(ACCENT))
                    .text_color(rgb(0xffffff))
                    .hover(|s| s.bg(rgb(0x4739af)))
            } else {
                s.bg(rgb(0xf7f8fc))
                    .text_color(rgb(INK))
                    .hover(|s| s.bg(rgb(0xecebf8)))
            }
        })
        .child(title.into())
        .on_click(click)
}
fn title(kicker: &'static str, name: &'static str, sub: &'static str) -> Div {
    col()
        .flex_none()
        .gap_1()
        .child(label(kicker, 12., ACCENT))
        .child(label(name, 27., INK))
        .child(label(sub, 14., MUTED))
}
fn entry(name: &'static str, help: impl Into<SharedString>) -> Div {
    col()
        .gap_1()
        .min_w_0()
        .flex_1()
        .child(label(name, 16., INK))
        .child(label(help, 13., MUTED))
}

impl Center {
    pub fn new(page: Page, launch: Launch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        Self {
            page,
            model: load(),
            focus,
            launch,
            status: String::new(),
            tool: 0,
            daemon: daemon_state(),
        }
    }
    pub fn can_leave(&mut self, cx: &mut Context<Self>) -> bool {
        if self.model.as_ref().is_ok_and(|s| s.dirty()) {
            if self.page == Page::Home {
                self.page = Page::General;
            }
            self.status = "设置尚未保存。请保存，或点「撤销更改」后再离开。".into();
            cx.notify();
            return false;
        }
        true
    }
    pub fn switch(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.status.clear();
        if page == Page::Home {
            self.daemon = daemon_state();
        }
        cx.notify();
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        self.status = match self.model.as_mut() {
            Ok(s) => s
                .save()
                .map(|()| "已保存，下次截图生效。".into())
                .unwrap_or_else(|e| e),
            Err(e) => e.clone(),
        };
        cx.notify();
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
            let answer = match paths.await {
                Ok(Ok(Some(mut paths))) => Ok(paths.pop()),
                Ok(Ok(None)) => Ok(None),
                Ok(Err(e)) => Err(e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            let _ = this.update(cx, |s, cx| {
                match answer {
                    Ok(Some(path)) if dir => {
                        if let Ok(model) = &mut s.model {
                            match path.into_os_string().into_string() {
                                Ok(v) => model.draft.dir = Some(v),
                                Err(_) => s.status = "配置目录必须是 UTF-8 路径".into(),
                            }
                        }
                    }
                    Ok(Some(path)) => s.launch(vec!["--edit".into(), path.into_os_string()], cx),
                    Ok(None) => (),
                    Err(e) => s.status = format!("文件选择器不可用：{e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn nav(
        &self,
        page: Page,
        id: &'static str,
        text: &'static str,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let active = self.page == page;
        interactive(id)
            .flex()
            .items_center()
            .h(px(38.))
            .px_3()
            .bg(rgb(if active { 0x444064 } else { 0x252e42 }))
            .border_color(rgb(if active { 0x9f92df } else { 0x36425b }))
            .text_color(rgb(0xf1f1ff))
            .text_size(px(14.))
            .hover(|s| s.bg(rgb(0x3e4963)))
            .child(text)
            .on_click(cx.listener(move |s, _, _, cx| s.switch(page, cx)))
    }
    fn home(&self, cx: &Context<Self>) -> Div {
        let capture = |id: &'static str,
                       tag: &'static str,
                       name: &'static str,
                       help: &'static str,
                       primary: bool,
                       arg: &'static str| {
            interactive(id)
                .flex_1()
                .flex()
                .flex_col()
                .justify_between()
                .min_w_0()
                .h(px(130.))
                .p_4()
                .bg(rgb(if primary { ACCENT } else { 0xffffff }))
                .hover(move |s| s.bg(rgb(if primary { 0x4d40b7 } else { 0xefeffc })))
                .child(label(tag, 12., if primary { 0xe4ddff } else { ACCENT }))
                .child(
                    col()
                        .gap_1()
                        .child(label(name, 23., if primary { 0xffffff } else { INK }))
                        .child(label(help, 13., if primary { 0xf0eaff } else { MUTED })),
                )
                .on_click(cx.listener(move |s, _, _, cx| s.launch(vec![arg.into()], cx)))
        };
        col()
            .gap_4()
            .child(title(
                "CAPTURE  /  01",
                "截图工作台",
                "选一种方式开始，进入熟悉的原生标注编辑器。",
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(capture(
                        "region",
                        "01   /   REGION",
                        "区域截图",
                        "智能吸附，也可以手动框选",
                        true,
                        "--region",
                    ))
                    .child(capture(
                        "screen",
                        "02   /   SCREEN",
                        "全屏截图",
                        "捕获当前输出的完整画面",
                        false,
                        "--screen",
                    )),
            )
            .child(
                card()
                    .child(row().child(entry(
                        "已有内容",
                        "继续编辑本地图片，或将剪贴板内容贴在屏幕上。",
                    )))
                    .child(
                        row()
                            .flex_wrap()
                            .child(button(
                                "打开图片…",
                                "edit",
                                false,
                                cx.listener(|s, _, _, cx| s.choose(false, cx)),
                            ))
                            .child(button(
                                "剪贴板贴图",
                                "pin",
                                false,
                                cx.listener(|s, _, _, cx| {
                                    s.launch(vec!["--pin-clipboard".into()], cx)
                                }),
                            )),
                    ),
            )
            .child(
                card()
                    .child(
                        row()
                            .child(entry("本次会话", self.daemon.clone()))
                            .child(button(
                                "刷新",
                                "status",
                                false,
                                cx.listener(|s, _, _, cx| {
                                    s.daemon = daemon_state();
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(label(
                        "关闭工作台即释放图形资源；后台不会保留设置窗口。",
                        13.,
                        MUTED,
                    )),
            )
    }
    fn general(&self, model: &Settings, cx: &Context<Self>) -> Div {
        let width = model.draft.niri.border_width;
        let shown = match width {
            NiriBorderWidth::Auto => "自动".into(),
            NiriBorderWidth::LogicalPx(v) => format!("{v} px"),
        };
        let dir = model
            .draft
            .dir
            .clone()
            .unwrap_or_else(|| "跟随系统图片目录".into());
        let bw = |id, text, delta| {
            button(
                text,
                id,
                false,
                cx.listener(move |s, _, _, cx| {
                    if let Ok(p) = &mut s.model {
                        p.draft.niri.border_width = match delta {
                            0 => NiriBorderWidth::Auto,
                            step => {
                                let v = match p.draft.niri.border_width {
                                    NiriBorderWidth::Auto => 0.,
                                    NiriBorderWidth::LogicalPx(v) => v,
                                };
                                NiriBorderWidth::LogicalPx((v + f64::from(step) * 0.5).max(0.))
                            }
                        };
                    }
                    cx.notify();
                }),
            )
        };
        col()
            .gap_3()
            .child(title(
                "SETTINGS  /  02",
                "常规设置",
                "修改后点保存。更改不需要重启后台。",
            ))
            .child(
                card()
                    .child(entry("截图保存目录", dir))
                    .child(
                        row()
                            .flex_wrap()
                            .child(button(
                                "选择目录…",
                                "pick-dir",
                                true,
                                cx.listener(|s, _, _, cx| s.choose(true, cx)),
                            ))
                            .child(button(
                                "使用系统默认",
                                "default-dir",
                                false,
                                cx.listener(|s, _, _, cx| {
                                    if let Ok(p) = &mut s.model {
                                        p.draft.dir = None;
                                    }
                                    cx.notify();
                                }),
                            )),
                    )
                    .when(std::env::var_os("BABRY_SAVE_DIR").is_some(), |s| {
                        s.child(label(
                            "当前设置了 BABRY_SAVE_DIR，环境变量优先于此处。",
                            12.,
                            MUTED,
                        ))
                    }),
            )
            .child(
                card()
                    .child(
                        row()
                            .child(entry("niri 窗口边框", "窗口吸附时，是否优先包含边框。"))
                            .child(button(
                                if model.draft.niri.include_border {
                                    "已包含边框"
                                } else {
                                    "仅窗口内容"
                                },
                                "border",
                                model.draft.niri.include_border,
                                cx.listener(|s, _, _, cx| {
                                    if let Ok(p) = &mut s.model {
                                        p.draft.niri.include_border = !p.draft.niri.include_border;
                                    }
                                    cx.notify();
                                }),
                            )),
                    )
                    .child(
                        row()
                            .child(label(format!("外扩宽度   {shown}"), 13., MUTED))
                            .child(bw("bw-minus", "−", -1))
                            .child(bw("bw-plus", "+", 1))
                            .child(bw("bw-auto", "自动", 0)),
                    ),
            )
            .child(
                card().child(
                    row()
                        .child(entry(
                            "文字识别 OCR",
                            if model.has_ocr {
                                "使用配置文件中的命令或 socket。"
                            } else {
                                "未配置识别后端；保留手写的命令与 socket 配置。"
                            },
                        ))
                        .when(model.has_ocr, |d| {
                            d.child(button(
                                if model.draft.ocr_enabled.unwrap_or(true) {
                                    "已启用"
                                } else {
                                    "已停用"
                                },
                                "ocr",
                                false,
                                cx.listener(|s, _, _, cx| {
                                    if let Ok(p) = &mut s.model {
                                        p.draft.ocr_enabled =
                                            Some(!p.draft.ocr_enabled.unwrap_or(true));
                                    }
                                    cx.notify();
                                }),
                            ))
                        }),
                ),
            )
    }
    fn brushes(&self, model: &Settings, cx: &Context<Self>) -> Div {
        let (key, name) = NAMES[self.tool];
        let mut tools = model.draft.tools;
        let r = *settings::range(&mut tools, key);
        let stepper = |field: &'static str, title: &'static str, value: u32| {
            let adjust = |id: String, amount: i32| {
                button(
                    if amount < 0 { "−" } else { "+" },
                    id,
                    false,
                    cx.listener(move |s, _, _, cx| {
                        if let Ok(p) = &mut s.model {
                            let r = settings::range(&mut p.draft.tools, key);
                            let ceiling = if key == "blur_strength" { 64 } else { 1024 };
                            match field {
                                "min" => {
                                    r.min = r.min.saturating_add_signed(amount).clamp(1, r.max);
                                    r.default = r.clamp(r.default);
                                }
                                "max" => {
                                    r.max =
                                        r.max.saturating_add_signed(amount).clamp(r.min, ceiling);
                                    r.default = r.clamp(r.default);
                                }
                                _ => r.default = r.clamp(r.default.saturating_add_signed(amount)),
                            }
                        }
                        cx.notify();
                    }),
                )
            };
            row().justify_between().child(label(title, 15., INK)).child(
                row()
                    .child(adjust(format!("{field}-minus"), -1))
                    .child(
                        label(value.to_string(), 16., INK)
                            .min_w(px(36.))
                            .text_center(),
                    )
                    .child(adjust(format!("{field}-plus"), 1)),
            )
        };
        col()
            .gap_3()
            .child(title(
                "TOOLS  /  03",
                "标注工具",
                "每种工具独立设置；未修改的工具保留原有继承关系。",
            ))
            .child(
                card()
                    .child(label("选择工具", 15., INK))
                    .child(row().flex_wrap().children(NAMES.iter().enumerate().map(
                        |(index, &(id, title))| {
                            button(
                                title,
                                id,
                                index == self.tool,
                                cx.listener(move |s, _, _, cx| {
                                    s.tool = index;
                                    cx.notify();
                                }),
                            )
                        },
                    ))),
            )
            .child(
                card()
                    .child(label(
                        format!(
                            "{name}   /   {}",
                            if key == "blur_strength" {
                                "强度"
                            } else {
                                "px"
                            }
                        ),
                        16.,
                        ACCENT,
                    ))
                    .child(stepper("default", "默认值", r.default))
                    .child(stepper("min", "最小值", r.min))
                    .child(stepper("max", "最大值", r.max)),
            )
    }
}

impl Render for Center {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.model.as_ref().is_ok_and(|m| m.dirty());
        let body = match (self.page, &self.model) {
            (Page::Home, _) => self.home(cx),
            (Page::General, Ok(m)) => self.general(m, cx),
            (Page::Brushes, Ok(m)) => self.brushes(m, cx),
            (_, Err(e)) => card()
                .child(label("配置无法载入", 19., INK))
                .child(label(e.clone(), 13., MUTED))
                .child(label("原文件未修改。修复后可点「重新载入」。", 13., MUTED)),
        };
        let side = col()
            .flex_none()
            .w(px(156.))
            .bg(rgb(0x1a2234))
            .px_3()
            .py_5()
            .child(
                row()
                    .child(
                        div()
                            .size(px(34.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_lg()
                            .bg(rgb(ACCENT))
                            .child(
                                div()
                                    .size(px(19.))
                                    .border_2()
                                    .rounded_sm()
                                    .border_color(rgb(0xffffff))
                                    .flex()
                                    .items_end()
                                    .justify_end()
                                    .child(div().size(px(6.)).rounded_full().bg(rgb(0xffd166))),
                            ),
                    )
                    .child(label("Babry", 23., 0xffffff)),
            )
            .child(label("截图与标注", 13., 0xc3cce1))
            .child(div().h(px(22.)))
            .child(self.nav(Page::Home, "home", "截图工作台", cx))
            .child(self.nav(Page::General, "general", "常规设置", cx))
            .child(self.nav(Page::Brushes, "brushes", "标注工具", cx))
            .child(div().flex_1())
            .child(label("GPUI  ·  分支预览", 12., 0xbfc4df));
        div()
            .flex()
            .flex_row()
            .id("window")
            .tab_group()
            .track_focus(&self.focus)
            .font_family("sans-serif")
            .size_full()
            .gap_0()
            .bg(rgb(BG))
            .text_color(rgb(INK))
            .on_action(|_: &Next, w, _| w.focus_next())
            .on_action(|_: &Prev, w, _| w.focus_prev())
            .on_action(cx.listener(|s, _: &Preferences, _, cx| s.switch(Page::General, cx)))
            .on_action(cx.listener(|s, _: &Close, _, cx| {
                if s.can_leave(cx) {
                    cx.quit();
                }
            }))
            .on_action(cx.listener(|s, _: &Save, _, cx| s.save(cx)))
            .child(side)
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap_0()
                    .child(
                        row()
                            .justify_between()
                            .px_4()
                            .py_1()
                            .flex_none()
                            .child(
                                label("BABRY    /    DESKTOP", 11., MUTED)
                                    .flex_1()
                                    .on_mouse_down(MouseButton::Left, |_, w, _| {
                                        w.start_window_move()
                                    }),
                            )
                            .child(button(
                                "关闭",
                                "close",
                                false,
                                cx.listener(|s, _, _, cx| {
                                    if s.can_leave(cx) {
                                        cx.quit();
                                    }
                                }),
                            )),
                    )
                    .child(
                        div()
                            // 切页后不能沿用上一页滚动条，否则首页截图按钮可能已滚出视口。
                            .id(match self.page {
                                Page::Home => "home-body",
                                Page::General => "general-body",
                                Page::Brushes => "tools-body",
                            })
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px_5()
                            .py_2()
                            .child(body),
                    )
                    .child(
                        row()
                            .flex_none()
                            .flex_wrap()
                            .bg(rgb(0xffffff))
                            .border_t_1()
                            .border_color(rgb(EDGE))
                            .px_4()
                            .py_2()
                            .child(
                                label(
                                    if !self.status.is_empty() {
                                        self.status.clone()
                                    } else if dirty {
                                        "有未保存的更改".into()
                                    } else if self.page == Page::Home {
                                        "截图前会关闭此窗口。".into()
                                    } else {
                                        "设置与 CLI 共用 config.toml".into()
                                    },
                                    12.,
                                    if dirty { ACCENT } else { MUTED },
                                )
                                .flex_1()
                                .min_w(px(100.)),
                            )
                            .when(self.page != Page::Home, |d| {
                                d.child(button(
                                    if dirty {
                                        "撤销更改"
                                    } else {
                                        "重新载入"
                                    },
                                    "revert",
                                    false,
                                    cx.listener(|s, _, _, cx| {
                                        if let Ok(p) = &mut s.model
                                            && p.dirty()
                                        {
                                            p.revert();
                                            s.status = "已撤销未保存的更改。".into();
                                        } else {
                                            s.model = load();
                                            s.status.clear();
                                        }
                                        cx.notify();
                                    }),
                                ))
                                .when(self.model.is_ok(), |d| {
                                    d.child(button(
                                        "保存设置",
                                        "save",
                                        true,
                                        cx.listener(|s, _, _, cx| s.save(cx)),
                                    ))
                                })
                            }),
                    ),
            )
    }
}
