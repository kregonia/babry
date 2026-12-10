//! Material Design 3 浅蓝 / 粉 / 绿三色和谐主题与共用控件。浅/深色仅切换色板，布局与命中区域保持一致。
use crate::icons::Icon;
use gpui::{
    App, ClickEvent, Div, FontWeight, SharedString, Stateful, Window, WindowAppearance, div,
    prelude::*, px, rgb,
};

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub rail: u32,
    pub paper: u32,
    pub surface: u32,
    pub ink: u32,
    pub muted: u32,
    pub line: u32,
    pub control: u32,
    pub hover: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub tint: u32,
    pub on_tint: u32,
    pub on_accent: u32,
    pub pink: u32,
    pub pink_tint: u32,
    pub on_pink_tint: u32,
    pub green: u32,
    pub green_tint: u32,
    pub on_green_tint: u32,
    pub warn: u32,
}
impl Theme {
    pub const LIGHT: Self = Self {
        dark: false,
        rail: 0xedf4fc,
        paper: 0xf7faff,
        surface: 0xffffff,
        ink: 0x1b2432,
        muted: 0x5a687c,
        line: 0xd8e4f0,
        control: 0xe8f0f9,
        hover: 0xdfeaf7,
        accent: 0x2b82d9,
        accent_hover: 0x1f6fc0,
        tint: 0xcfe7ff,
        on_tint: 0x0d345c,
        on_accent: 0xffffff,
        pink: 0xd45b8c,
        pink_tint: 0xfce0ec,
        on_pink_tint: 0x6b1d3f,
        green: 0x279164,
        green_tint: 0xd4f5e4,
        on_green_tint: 0x124730,
        warn: 0xb5486e,
    };
    pub const DARK: Self = Self {
        dark: true,
        rail: 0x181f2a,
        paper: 0x11161f,
        surface: 0x1c2432,
        ink: 0xe6eef9,
        muted: 0x9ba9bf,
        line: 0x2d394c,
        control: 0x253042,
        hover: 0x2d3b50,
        accent: 0x8cc8ff,
        accent_hover: 0xa8d6ff,
        tint: 0x1e3c5c,
        on_tint: 0xd2ebff,
        on_accent: 0x0c243d,
        pink: 0xf7a8c8,
        pink_tint: 0x4a2438,
        on_pink_tint: 0xffd6e7,
        green: 0x8ce6b8,
        green_tint: 0x193f31,
        on_green_tint: 0xc2f7dc,
        warn: 0xf59bb8,
    };
    pub fn system(a: WindowAppearance) -> Self {
        if matches!(a, WindowAppearance::Dark | WindowAppearance::VibrantDark) {
            Self::DARK
        } else {
            Self::LIGHT
        }
    }
    pub fn hue(self, light: u32, dark: u32) -> u32 {
        if self.dark { dark } else { light }
    }
}
/// 窄窗仍保留带文字的侧栏，不改回顶栏。右栏四周、标题与表单共享同一条对齐线。
#[derive(Copy, Clone)]
pub struct Layout {
    pub rail: f32,
    pub inset: f32,
}
impl Layout {
    pub fn new(width: f32) -> Self {
        if width < 610. {
            Self {
                rail: 122.,
                inset: 14.,
            }
        } else {
            Self {
                rail: 148.,
                inset: 20.,
            }
        }
    }
}
pub fn row() -> Div {
    div().flex().flex_row().items_center()
}
pub fn col() -> Div {
    div().flex().flex_col()
}
pub fn text(s: impl Into<SharedString>, n: f32, color: u32) -> Div {
    div()
        .text_size(px(n))
        .line_height(px((n * 1.4).round()))
        .text_color(rgb(color))
        .child(s.into())
}
pub fn strong(s: impl Into<SharedString>, n: f32, color: u32) -> Div {
    text(s, n, color).font_weight(FontWeight::SEMIBOLD)
}
pub fn caption(s: &'static str, t: Theme) -> Div {
    strong(s, 12., t.ink)
}
pub fn group(t: Theme) -> Div {
    col()
        .flex_none()
        .w_full()
        .rounded(px(14.))
        .border_1()
        .border_color(rgb(t.line))
        .bg(rgb(t.surface))
        .overflow_hidden()
}
pub fn section(title: &'static str, body: Div, t: Theme) -> Div {
    col()
        .gap(px(5.))
        .child(caption(title, t).pl(px(2.)))
        .child(body)
}
pub fn divider(t: Theme) -> Div {
    div().flex_none().mx(px(12.)).h(px(1.)).bg(rgb(t.line))
}
pub fn list_row() -> Div {
    row()
        .flex_none()
        .min_h(px(42.))
        .gap(px(10.))
        .px(px(12.))
        .py(px(5.))
}
pub fn desc(title: &'static str, help: impl Into<SharedString>, t: Theme) -> Div {
    col()
        .min_w_0()
        .flex_1()
        .child(strong(title, 13., t.ink))
        .child(text(help, 11.5, t.muted))
}
pub fn tile_tinted(icon: Icon, bg: u32, fg: u32) -> Div {
    row()
        .flex_none()
        .justify_center()
        .size(px(30.))
        .rounded(px(9.))
        .bg(rgb(bg))
        .child(icon.draw(15., fg))
}
pub fn tile(icon: Icon, t: Theme) -> Div {
    tile_tinted(icon, t.tint, t.on_tint)
}
pub fn card(title: &'static str, body: Div, t: Theme) -> Div {
    group(t)
        .py(px(8.))
        .child(caption(title, t).px(px(12.)).mb(px(4.)))
        .child(body)
}
pub fn label(title: &'static str, t: Theme) -> Div {
    text(title, 13., t.ink).flex_1().min_w_0()
}
pub fn hot(id: impl Into<SharedString>, t: Theme) -> Stateful<Div> {
    div()
        .id(id.into())
        .tab_index(0)
        .cursor_pointer()
        .border_1()
        .border_color(gpui::transparent_black())
        .focus(move |s| s.border_color(rgb(t.accent)))
        .active(|s| s.opacity(0.82))
}
pub fn button(
    id: &'static str,
    title: &'static str,
    primary: bool,
    t: Theme,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    hot(id, t)
        .flex()
        .items_center()
        .justify_center()
        .flex_none()
        .rounded_full()
        .h(px(28.))
        .px(px(13.))
        .bg(rgb(if primary { t.accent } else { t.control }))
        .hover(move |s| {
            s.bg(rgb(if primary {
                t.accent_hover
            } else {
                t.hover
            }))
        })
        .child(text(title, 12., if primary { t.on_accent } else { t.ink }).whitespace_nowrap())
        .on_click(f)
}
pub fn icon_button(
    id: &'static str,
    icon: Icon,
    t: Theme,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    hot(id, t)
        .flex()
        .flex_none()
        .justify_center()
        .items_center()
        .size(px(26.))
        .rounded_full()
        .hover(move |s| s.bg(rgb(t.hover)))
        .child(icon.draw(14., t.muted))
        .on_click(f)
}
pub fn cluster(t: Theme) -> Div {
    row()
        .flex_none()
        .bg(rgb(t.control))
        .p(px(2.))
        .rounded_full()
        .gap(px(2.))
}
pub fn segment(
    id: &'static str,
    name: &'static str,
    on: bool,
    t: Theme,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    hot(id, t)
        .flex()
        .items_center()
        .justify_center()
        .h(px(22.))
        .px(px(9.))
        .rounded_full()
        .when(on, |s| s.bg(rgb(t.surface)).shadow_sm())
        .when(!on, |s| s.hover(move |s| s.bg(rgb(t.hover))))
        .child(text(name, 12., if on { t.ink } else { t.muted }).whitespace_nowrap())
        .on_click(f)
}
pub fn toggle(
    id: &'static str,
    on: bool,
    t: Theme,
    f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    hot(id, t)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(40.))
        .h(px(28.))
        .rounded_full()
        .child(
            row()
                .w(px(36.))
                .h(px(20.))
                .px(px(2.))
                .rounded_full()
                .bg(rgb(if on {
                    t.accent
                } else {
                    t.hue(0x9aa8ba, 0x526176)
                }))
                .when(on, |s| s.justify_end())
                .child(div().size(px(15.)).rounded_full().bg(rgb(if on {
                    t.on_accent
                } else {
                    0xffffff
                }))),
        )
        .on_click(f)
}
