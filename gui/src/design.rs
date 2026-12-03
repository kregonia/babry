//! 工作台的共用控件。浅/深色只更换色板；两栏的字号、对齐线和命中区域不变。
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
    pub tint: u32,
    pub on_accent: u32,
    pub warn: u32,
}
impl Theme {
    pub const LIGHT: Self = Self {
        dark: false,
        rail: 0xeef2f8,
        paper: 0xf9fafc,
        surface: 0xffffff,
        ink: 0x232831,
        muted: 0x626b78,
        line: 0xdfe2e8,
        control: 0xeff1f5,
        hover: 0xe8ecf2,
        accent: 0x325c9d,
        tint: 0xd9e6fa,
        on_accent: 0xffffff,
        warn: 0x875118,
    };
    pub const DARK: Self = Self {
        dark: true,
        rail: 0x21252c,
        paper: 0x191d22,
        surface: 0x242930,
        ink: 0xe6e9ee,
        muted: 0xa6afbc,
        line: 0x373e48,
        control: 0x303946,
        hover: 0x35404d,
        accent: 0xa9c8ff,
        tint: 0x34445a,
        on_accent: 0x172c49,
        warn: 0xe9bb7f,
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
        .rounded(px(8.))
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
    div().flex_none().mx(px(11.)).h(px(1.)).bg(rgb(t.line))
}
pub fn list_row() -> Div {
    row()
        .flex_none()
        .min_h(px(39.))
        .gap(px(8.))
        .px(px(11.))
        .py(px(4.))
}
pub fn desc(title: &'static str, help: impl Into<SharedString>, t: Theme) -> Div {
    col()
        .min_w_0()
        .flex_1()
        .child(strong(title, 13., t.ink))
        .child(text(help, 11.5, t.muted))
}
pub fn tile(icon: Icon, t: Theme) -> Div {
    row()
        .flex_none()
        .justify_center()
        .size(px(26.))
        .rounded(px(6.))
        .bg(rgb(t.control))
        .child(icon.draw(15., t.ink))
}
pub fn card(title: &'static str, body: Div, t: Theme) -> Div {
    group(t)
        .py(px(8.))
        .child(caption(title, t).px(px(11.)).mb(px(4.)))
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
        .rounded(px(5.))
        .h(px(26.))
        .px(px(9.))
        .bg(rgb(if primary { t.accent } else { t.control }))
        .hover(move |s| {
            s.bg(rgb(if primary {
                t.hue(0x284f82, 0xc3d8fa)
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
        .rounded(px(5.))
        .hover(move |s| s.bg(rgb(t.hover)))
        .child(icon.draw(14., t.muted))
        .on_click(f)
}
pub fn cluster(t: Theme) -> Div {
    row()
        .flex_none()
        .bg(rgb(t.control))
        .p(px(2.))
        .rounded(px(6.))
        .gap(px(1.))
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
        .px(px(7.))
        .rounded(px(4.))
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
        .w(px(37.))
        .h(px(28.))
        .rounded(px(6.))
        .child(
            row()
                .w(px(31.))
                .h(px(18.))
                .px(px(2.))
                .rounded_full()
                .bg(rgb(if on {
                    t.accent
                } else {
                    t.hue(0x919aa6, 0x657181)
                }))
                .when(on, |s| s.justify_end())
                .child(div().size(px(14.)).rounded_full().bg(rgb(if on {
                    t.on_accent
                } else {
                    0xffffff
                }))),
        )
        .on_click(f)
}
