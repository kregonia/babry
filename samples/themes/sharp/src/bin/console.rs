//! 直角极简主题独立控制台外挂（`console`）。
//!
//! 视觉与布局完全不同于默认圆角侧栏控制台：
//! - 顶部水平选项卡 + 2px 青绿强调线 + 0px 全直角方块布局
//! - 完整遵守 Babry 外部控制台协议（`--settings`、`BABRY_EXE`、`presentation` 单实例锁、`config.toml` 编辑与 `--list-themes` 主题切换）
use babry::{
    config::{self, Appearance},
    daemon, presentation,
    theme::{self, ThemeInfo},
};
use gpui::{
    App, Application, Context, Div, FocusHandle, KeyBinding, MouseButton, PathPromptOptions,
    Stateful, TitlebarOptions, Window, WindowAppearance, WindowBounds, WindowOptions, actions, div,
    prelude::*, px, rgb, size,
};
use smol::{Timer, future, net::unix::UnixListener, prelude::*};
use std::{
    cell::RefCell,
    ffi::OsString,
    fs,
    io::{self, ErrorKind, Write},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    time::Duration,
};
use toml_edit::{DocumentMut, Item, Table, Value};

#[cfg(target_env = "gnu")]
#[unsafe(no_mangle)]
extern "C" fn acosf(x: f32) -> f32 {
    if x.abs() > 1.0 {
        return f32::NAN;
    }
    let (x, root) = (
        f64::from(x),
        (1.0 - f64::from(x) * f64::from(x)).max(0.0).sqrt(),
    );
    let angle = if x >= 0.0 {
        root.atan2(x)
    } else {
        std::f64::consts::PI - root.atan2(-x)
    };
    angle as f32
}

#[cfg(target_env = "gnu")]
#[unsafe(no_mangle)]
extern "C" fn asinf(x: f32) -> f32 {
    if x.abs() > 1.0 {
        return f32::NAN;
    }
    let x = f64::from(x);
    let root = (1.0 - x * x).max(0.0).sqrt();
    x.atan2(root) as f32
}

#[cfg(target_env = "gnu")]
#[unsafe(no_mangle)]
extern "C" fn atan2f(y: f32, x: f32) -> f32 {
    f64::from(y).atan2(f64::from(x)) as f32
}

#[derive(Clone, Copy)]
struct Palette {
    bg: u32,
    panel: u32,
    panel_alt: u32,
    border: u32,
    accent: u32,
    accent_ink: u32,
    accent_tint: u32,
    ink: u32,
    muted: u32,
    hover: u32,
    warn: u32,
}

impl Palette {
    const DARK: Self = Self {
        bg: 0x101216,
        panel: 0x171a20,
        panel_alt: 0x20242c,
        border: 0x3b4250,
        accent: 0x00e096,
        accent_ink: 0x0a1612,
        accent_tint: 0x133229,
        ink: 0xf2f5fa,
        muted: 0x949caa,
        hover: 0x2a303b,
        warn: 0xff5e72,
    };
    const LIGHT: Self = Self {
        bg: 0xf1f3f6,
        panel: 0xffffff,
        panel_alt: 0xe6eaf0,
        border: 0x919aaa,
        accent: 0x00966e,
        accent_ink: 0xffffff,
        accent_tint: 0xd9f5eb,
        ink: 0x14181e,
        muted: 0x5d6574,
        hover: 0xe2e7ee,
        warn: 0xd13247,
    };

    fn resolve(app: Appearance, sys: WindowAppearance) -> Self {
        match app {
            Appearance::Dark => Self::DARK,
            Appearance::Light => Self::LIGHT,
            Appearance::System => {
                if matches!(sys, WindowAppearance::Dark | WindowAppearance::VibrantDark) {
                    Self::DARK
                } else {
                    Self::LIGHT
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Capture,
    Settings,
}

actions!(babry_sharp_console, [Close, Save]);

struct SharpConsole {
    tab: Tab,
    appearance: Appearance,
    theme_id: String,
    saved_appearance: Appearance,
    saved_theme_id: String,
    themes: Vec<ThemeInfo>,
    dropdown_open: bool,
    status: String,
    error: bool,
    daemon: (String, bool),
    focus: FocusHandle,
    launch: Rc<RefCell<Option<Vec<OsString>>>>,
}

fn load_config() -> Result<(Appearance, String), String> {
    let appearance = config::resolve_appearance()?;
    let theme = config::resolve_theme_id()?;
    Ok((appearance, theme))
}

fn patch_gui_config(appearance: Appearance, theme: &str) -> Result<(), String> {
    let path = config::default_config_path().ok_or("找不到 XDG_CONFIG_HOME 或 HOME")?;
    let target = match fs::symlink_metadata(&path) {
        Ok(m) if m.is_symlink() => {
            return Err("配置文件是符号链接；未直接覆盖".into());
        }
        Ok(_) => &path,
        Err(e) if e.kind() == ErrorKind::NotFound => &path,
        Err(e) => return Err(e.to_string()),
    };
    let source = match fs::read_to_string(target) {
        Ok(s) => s,
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    let mut doc = source
        .parse::<DocumentMut>()
        .map_err(|e| format!("解析配置失败: {e}"))?;
    if !doc.as_table().contains_key("gui") {
        let mut t = Table::new();
        t.set_implicit(true);
        doc.as_table_mut().insert("gui", Item::Table(t));
    }
    let gui = doc
        .get_mut("gui")
        .and_then(Item::as_table_like_mut)
        .ok_or("[gui] 必须是配置表")?;
    gui.insert("appearance", Item::Value(Value::from(appearance.key())));
    gui.insert("theme", Item::Value(Value::from(theme)));

    let parent = target.parent().ok_or("配置路径缺少父目录")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let text = doc.to_string();
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    tmp.write_all(text.as_bytes())
        .and_then(|()| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    config::validate_file(tmp.path())?;
    tmp.persist(target)
        .map_err(|e| format!("无法保存配置: {}", e.error))?;
    Ok(())
}

fn daemon_state() -> (String, bool) {
    match daemon::send(&daemon::Request::Status) {
        Ok(Some(r)) => (r.message, r.ok),
        Ok(None) => ("按需运行".into(), false),
        Err(e) => (e, false),
    }
}

fn resolve_babry_exe() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("BABRY_EXE")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        && p.is_file()
    {
        return Ok(p);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    for ancestor in [
        exe.with_file_name("babry"),
        exe.parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .map(|p| p.join("babry"))
            .unwrap_or_default(),
        exe.parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .map(|p| p.join("bin/babry"))
            .unwrap_or_default(),
    ] {
        if ancestor.is_file() {
            return Ok(ancestor);
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("babry");
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err("找不到 babry 主程序，请通过 BABRY_EXE 指定".into())
}

impl SharpConsole {
    fn new(
        tab: Tab,
        launch: Rc<RefCell<Option<Vec<OsString>>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        let (appearance, theme_id) = load_config().unwrap_or((Appearance::System, "sharp".into()));
        Self {
            tab,
            appearance,
            theme_id: theme_id.clone(),
            saved_appearance: appearance,
            saved_theme_id: theme_id,
            themes: theme::list_themes(),
            dropdown_open: false,
            status: String::new(),
            error: false,
            daemon: daemon_state(),
            focus,
            launch,
        }
    }

    fn dirty(&self) -> bool {
        self.appearance != self.saved_appearance || self.theme_id != self.saved_theme_id
    }

    fn can_leave(&mut self, cx: &mut Context<Self>) -> bool {
        if self.dirty() {
            self.tab = Tab::Settings;
            self.status = "有未保存的主题或外观更改，请先保存或还原。".into();
            self.error = true;
            cx.notify();
            false
        } else {
            true
        }
    }

    fn switch_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.dropdown_open = false;
        if tab == Tab::Settings {
            self.themes = theme::list_themes();
        } else {
            self.daemon = daemon_state();
        }
        cx.notify();
    }

    fn launch_cmd(&mut self, args: Vec<OsString>, cx: &mut Context<Self>) {
        if self.can_leave(cx) {
            self.launch.replace(Some(args));
            cx.quit();
        }
    }

    fn choose_image(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("打开图片进行标注".into()),
        });
        cx.spawn(async move |this, cx| {
            let res = paths.await;
            let _ = this.update(cx, |s, cx| {
                if let Ok(Ok(Some(mut list))) = res
                    && let Some(p) = list.pop()
                {
                    s.launch_cmd(vec!["--edit".into(), p.into_os_string()], cx);
                }
            });
        })
        .detach();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        match patch_gui_config(self.appearance, &self.theme_id) {
            Ok(()) => {
                self.saved_appearance = self.appearance;
                self.saved_theme_id = self.theme_id.clone();
                self.dropdown_open = false;
                self.error = false;
                self.status = "配置已保存".into();
                if self.console_needs_handoff(&self.theme_id) {
                    self.launch.replace(Some(vec!["--settings".into()]));
                    cx.quit();
                    return;
                }
            }
            Err(e) => {
                self.error = true;
                self.status = e;
            }
        }
        cx.notify();
    }

    fn console_needs_handoff(&self, theme_id: &str) -> bool {
        let Ok(target) = theme::resolve_console_exe(theme_id) else {
            return false;
        };
        let Ok(current) = std::env::current_exe() else {
            return false;
        };
        let target_canon = fs::canonicalize(&target).unwrap_or(target);
        let current_canon = fs::canonicalize(&current).unwrap_or(current);
        target_canon != current_canon
    }

    fn btn(
        &self,
        id: &'static str,
        label: &'static str,
        primary: bool,
        p: Palette,
        on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .h(px(30.))
            .px(px(14.))
            .border_1()
            .border_color(rgb(if primary { p.accent } else { p.border }))
            .bg(rgb(if primary { p.accent } else { p.panel_alt }))
            .hover(move |s| s.bg(rgb(if primary { p.accent } else { p.hover })))
            .text_size(px(12.))
            .text_color(rgb(if primary { p.accent_ink } else { p.ink }))
            .child(label)
            .on_click(cx.listener(move |s, _, _, cx| on_click(s, cx)))
    }
}

impl Render for SharpConsole {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::resolve(self.appearance, w.appearance());
        let tab_btn = |id: &'static str, label: &'static str, tab: Tab| {
            let active = self.tab == tab;
            div()
                .id(id)
                .cursor_pointer()
                .flex()
                .items_center()
                .h(px(36.))
                .px(px(16.))
                .border_b_2()
                .border_color(rgb(if active { p.accent } else { p.panel }))
                .bg(rgb(if active { p.accent_tint } else { p.panel }))
                .hover(move |s| s.bg(rgb(if active { p.accent_tint } else { p.hover })))
                .text_size(px(12.5))
                .text_color(rgb(if active { p.accent } else { p.muted }))
                .child(label)
                .on_click(cx.listener(move |s, _, _, cx| s.switch_tab(tab, cx)))
        };

        let topbar = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .h(px(40.))
            .bg(rgb(p.panel))
            .border_t_2()
            .border_b_1()
            .border_color(rgb(p.border))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(
                        div()
                            .px(px(14.))
                            .h(px(36.))
                            .flex()
                            .items_center()
                            .border_r_1()
                            .border_color(rgb(p.border))
                            .text_size(px(12.5))
                            .text_color(rgb(p.accent))
                            .child("BABRY // SHARP 控制台")
                            .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move()),
                    )
                    .child(tab_btn("tab-cap", "截图工作台", Tab::Capture))
                    .child(tab_btn("tab-set", "主题与外观", Tab::Settings)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.))
                    .pr(px(10.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(if self.daemon.1 { p.accent } else { p.muted }))
                            .child(format!("[{}]", self.daemon.0)),
                    )
                    .child(
                        div()
                            .id("win-close")
                            .cursor_pointer()
                            .px(px(9.))
                            .py(px(3.))
                            .border_1()
                            .border_color(rgb(p.border))
                            .bg(rgb(p.panel_alt))
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .text_size(px(11.5))
                            .text_color(rgb(p.ink))
                            .child("X")
                            .on_click(cx.listener(|s, _, _, cx| {
                                if s.can_leave(cx) {
                                    cx.quit();
                                }
                            })),
                    ),
            );

        let body = match self.tab {
            Tab::Capture => {
                let action_tile = |id: &'static str,
                                   tag: &'static str,
                                   title: &'static str,
                                   hint: &'static str,
                                   f: fn(&mut Self, &mut Context<Self>)| {
                    div()
                        .id(id)
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .p(px(14.))
                        .bg(rgb(p.panel))
                        .border_1()
                        .border_color(rgb(p.border))
                        .hover(move |s| s.border_color(rgb(p.accent)).bg(rgb(p.panel_alt)))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .text_color(rgb(p.ink))
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(rgb(p.muted))
                                        .child(hint),
                                ),
                        )
                        .child(
                            div()
                                .px(px(8.))
                                .py(px(3.))
                                .border_1()
                                .border_color(rgb(p.accent))
                                .bg(rgb(p.accent_tint))
                                .text_size(px(11.))
                                .text_color(rgb(p.accent))
                                .child(tag),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| f(s, cx)))
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(action_tile(
                        "act-region",
                        "--region",
                        "智能区域截图",
                        "悬停窗口吸附 / 手动框选 / 进入直角 HUD 编辑",
                        |s, cx| s.launch_cmd(vec!["--region".into()], cx),
                    ))
                    .child(action_tile(
                        "act-screen",
                        "--screen",
                        "全屏截图编辑",
                        "截取当前显示器画面并打开标注工具栏",
                        |s, cx| s.launch_cmd(vec!["--screen".into()], cx),
                    ))
                    .child(action_tile(
                        "act-pin",
                        "--pin-clipboard",
                        "剪贴板贴图",
                        "将剪贴板图片或文字直接贴图到屏幕",
                        |s, cx| s.launch_cmd(vec!["--pin-clipboard".into()], cx),
                    ))
                    .child(action_tile(
                        "act-edit",
                        "--edit",
                        "打开图片标注…",
                        "从本地选取已有图片文件继续编辑",
                        |s, cx| s.choose_image(cx),
                    ))
            }
            Tab::Settings => {
                let current_name = self
                    .themes
                    .iter()
                    .find(|t| t.id == self.theme_id)
                    .map(|t| t.name.clone())
                    .unwrap_or_else(|| self.theme_id.clone());

                let app_row = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .p(px(12.))
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.border))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_size(px(13.)).text_color(rgb(p.ink)).child("界面明暗模式"))
                            .child(div().text_size(px(11.)).text_color(rgb(p.muted)).child("同步控制外部工作台与截图 HUD 配色")),
                    )
                    .child(
                        div().flex().flex_row().gap(px(4.)).children(
                            [
                                ("app-sys", "跟随系统", Appearance::System),
                                ("app-light", "浅色", Appearance::Light),
                                ("app-dark", "深色", Appearance::Dark),
                            ]
                            .into_iter()
                            .map(|(id, label, val)| {
                                let on = self.appearance == val;
                                div()
                                    .id(id)
                                    .cursor_pointer()
                                    .px(px(10.))
                                    .py(px(5.))
                                    .border_1()
                                    .border_color(rgb(if on { p.accent } else { p.border }))
                                    .bg(rgb(if on { p.accent_tint } else { p.panel_alt }))
                                    .text_size(px(12.))
                                    .text_color(rgb(if on { p.accent } else { p.ink }))
                                    .child(label)
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        s.appearance = val;
                                        s.status.clear();
                                        s.error = false;
                                        cx.notify();
                                    }))
                            }),
                        ),
                    );

                let theme_section = if self.themes.len() >= 2 {
                    let trigger = div()
                        .id("sharp-theme-trigger")
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .px(px(12.))
                        .h(px(30.))
                        .border_1()
                        .border_color(rgb(if self.dropdown_open { p.accent } else { p.border }))
                        .bg(rgb(p.panel_alt))
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .text_size(px(12.))
                        .text_color(rgb(p.ink))
                        .child(current_name)
                        .child(div().text_color(rgb(p.accent)).child(if self.dropdown_open { "^" } else { "v" }))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.dropdown_open = !s.dropdown_open;
                            cx.notify();
                        }));

                    div()
                        .flex()
                        .flex_col()
                        .bg(rgb(p.panel))
                        .border_1()
                        .border_color(rgb(p.border))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .p(px(12.))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .child(div().text_size(px(13.)).text_color(rgb(p.ink)).child("界面主题外挂"))
                                        .child(div().text_size(px(11.)).text_color(rgb(p.muted)).child("保存后将切换到对应主题的控制台与截图 HUD")),
                                )
                                .child(trigger),
                        )
                        .when(self.dropdown_open, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .border_t_1()
                                    .border_color(rgb(p.border))
                                    .bg(rgb(p.panel_alt))
                                    .p(px(6.))
                                    .gap(px(4.))
                                    .children(self.themes.iter().enumerate().map(|(i, item)| {
                                        let active = item.id == self.theme_id;
                                        let id = item.id.clone();
                                        let name = item.name.clone();
                                        let sub = item.description.clone().unwrap_or_else(|| item.id.clone());
                                        div()
                                            .id(("sharp-opt", i))
                                            .cursor_pointer()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .px(px(10.))
                                            .py(px(7.))
                                            .border_1()
                                            .border_color(rgb(if active { p.accent } else { p.border }))
                                            .bg(rgb(if active { p.accent_tint } else { p.panel }))
                                            .hover(move |s| s.bg(rgb(p.hover)))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .child(div().text_size(px(12.5)).text_color(rgb(if active { p.accent } else { p.ink })).child(name))
                                                    .child(div().text_size(px(10.5)).text_color(rgb(p.muted)).child(sub)),
                                            )
                                            .when(active, |r| {
                                                r.child(div().text_size(px(11.)).text_color(rgb(p.accent)).child("[当前]"))
                                            })
                                            .on_click(cx.listener(move |s, _, _, cx| {
                                                s.theme_id = id.clone();
                                                s.dropdown_open = false;
                                                s.status.clear();
                                                s.error = false;
                                                cx.notify();
                                            }))
                                    })),
                            )
                        })
                } else {
                    div()
                };

                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(app_row)
                    .child(theme_section)
                    .child(
                        div()
                            .p(px(10.))
                            .bg(rgb(p.panel))
                            .border_1()
                            .border_color(rgb(p.border))
                            .text_size(px(11.5))
                            .text_color(rgb(p.muted))
                            .child("提示：本窗口由外挂主题包 themes/sharp/console 独立进程渲染；切回「默认主题」并保存后将热切换回原生 GPUI 圆角控制台。"),
                    )
            }
        };

        let footer = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .h(px(44.))
            .px(px(14.))
            .bg(rgb(p.panel))
            .border_t_1()
            .border_color(rgb(p.border))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(if self.error {
                        p.warn
                    } else if self.dirty() {
                        p.accent
                    } else {
                        p.muted
                    }))
                    .child(if !self.status.is_empty() {
                        self.status.clone()
                    } else if self.dirty() {
                        "配置已修改，点击右侧「保存并应用」生效".into()
                    } else {
                        format!("当前激活主题: {}", self.saved_theme_id)
                    }),
            )
            .when(self.tab == Tab::Settings, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.))
                        .child(self.btn(
                            "btn-revert",
                            "还原",
                            false,
                            p,
                            |s, cx| {
                                s.appearance = s.saved_appearance;
                                s.theme_id = s.saved_theme_id.clone();
                                s.dropdown_open = false;
                                s.status = "已还原更改".into();
                                s.error = false;
                                cx.notify();
                            },
                            cx,
                        ))
                        .child(self.btn(
                            "btn-save",
                            "保存并应用",
                            true,
                            p,
                            |s, cx| s.save(cx),
                            cx,
                        )),
                )
            });

        div()
            .id("sharp-root")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(p.bg))
            .text_color(rgb(p.ink))
            .on_action(cx.listener(|s, _: &Close, _, cx| {
                if s.dropdown_open {
                    s.dropdown_open = false;
                    cx.notify();
                    return;
                }
                if s.can_leave(cx) {
                    cx.quit();
                }
            }))
            .on_action(cx.listener(|s, _: &Save, _, cx| s.save(cx)))
            .child(topbar)
            .child(
                div()
                    .id("sharp-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(16.))
                    .child(body),
            )
            .child(footer)
    }
}

fn main() {
    if let Err(err) = run() {
        eprintln!("babry sharp console: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let settings = match args.as_slice() {
        [] => false,
        [s] if s == "--settings" || s == "--setting" => true,
        _ => return Err("用法：console [--settings]".into()),
    };
    if gpui::guess_compositor() == "Headless" {
        return Err("找不到 Wayland 或 X11 显示会话".into());
    }
    let native = resolve_babry_exe()?;
    let Some((_lease, listener)) = presentation::open_panel(settings)? else {
        return Ok(());
    };
    let listener = UnixListener::try_from(listener).map_err(|e| e.to_string())?;
    let launch = Rc::new(RefCell::new(None::<Vec<OsString>>));
    let error = Rc::new(RefCell::new(None));

    Application::new().run({
        let launch = launch.clone();
        let error = error.clone();
        move |cx: &mut App| {
            cx.bind_keys([
                KeyBinding::new("escape", Close, None),
                KeyBinding::new("ctrl-s", Save, None),
            ]);
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let window = cx.open_window(
                WindowOptions {
                    app_id: Some("io.github.kregonia.Babry".into()),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Babry [直角极简控制台]".into()),
                        ..Default::default()
                    }),
                    window_bounds: Some(WindowBounds::centered(size(px(640.), px(440.)), cx)),
                    window_min_size: Some(size(px(480.), px(340.))),
                    is_minimizable: false,
                    ..Default::default()
                },
                |window, cx| {
                    let entity = cx.new(|cx| {
                        SharpConsole::new(
                            if settings { Tab::Settings } else { Tab::Capture },
                            launch,
                            window,
                            cx,
                        )
                    });
                    window.on_window_should_close(cx, {
                        let entity = entity.downgrade();
                        move |_, cx| entity.update(cx, |s, cx| s.can_leave(cx)).unwrap_or(true)
                    });
                    entity
                },
            );
            let window = match window {
                Ok(w) => w,
                Err(e) => {
                    error.replace(Some(format!("无法创建控制台窗口：{e}")));
                    cx.quit();
                    return;
                }
            };
            cx.activate(true);
            cx.spawn(async move |cx| {
                while let Ok((mut stream, _)) = listener.accept().await {
                    let mut op = [0];
                    let read = future::or(stream.read_exact(&mut op), async {
                        Timer::after(Duration::from_secs(2)).await;
                        Err(io::ErrorKind::TimedOut.into())
                    })
                    .await;
                    if read.is_err() {
                        continue;
                    }
                    let accepted = window
                        .update(cx, |s, w, cx| match op[0] {
                            presentation::YIELD => s.can_leave(cx),
                            presentation::HOME | presentation::SETTINGS => {
                                s.switch_tab(
                                    if op[0] == presentation::HOME {
                                        Tab::Capture
                                    } else {
                                        Tab::Settings
                                    },
                                    cx,
                                );
                                w.activate_window();
                                true
                            }
                            _ => false,
                        })
                        .unwrap_or(false);
                    let _ = stream.write_all(if accepted { b"+" } else { b"-" }).await;
                    if accepted && op[0] == presentation::YIELD {
                        let _ = cx.update(|cx| cx.quit());
                        break;
                    }
                }
            })
            .detach();
        }
    });
    if let Some(e) = error.take() {
        return Err(e);
    }
    if let Some(args) = launch.take() {
        let e = Command::new(native)
            .args(args)
            .env("BABRY_PANEL_HANDOFF", "1")
            .exec();
        return Err(format!("无法启动原生 Babry: {e}"));
    }
    Ok(())
}
