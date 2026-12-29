//! Material Design 3 浅蓝 / 粉 / 绿三色和谐主题与共用控件。浅/深色仅切换色板，布局与命中区域保持一致。
use crate::icons::Icon;
use gpui::{
    App, ClickEvent, Div, FontWeight, SharedString, Stateful, Window, WindowAppearance, div,
    prelude::*, px, rgb,
};

use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
    pub rail: u32,
    pub paper: u32,
    pub surface: u32,
    pub preview_surface: u32,
    pub preview_outline: u32,
    pub ink: u32,
    pub muted: u32,
    pub line: u32,
    pub control: u32,
    pub toggle_off: u32,
    pub track: u32,
    pub preview_shadow: u32,
    pub highlighter_ink: u32,
    pub segment_fill: u32,
    pub segment_ink: u32,
    pub segment_outline: Option<u32>,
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

/// 气泡沿用工作台配色。皮肤只提供样式，滑块、样张和定位规则由各主题共用。
#[derive(Clone, Copy)]
pub struct PreviewStyle {
    pub surface: u32,
    pub outline: u32,
    pub label: u32,
    pub radius: gpui::Pixels,
    pub shadow: gpui::Hsla,
}
impl Theme {
    pub fn preview(self) -> PreviewStyle {
        PreviewStyle {
            surface: self.preview_surface,
            outline: self.preview_outline,
            label: self.on_tint,
            radius: rad(12.),
            shadow: gpui::rgba(self.preview_shadow).into(),
        }
    }
}

static SNIPASTE_SKIN: AtomicBool = AtomicBool::new(cfg!(feature = "snipaste"));

pub fn is_sharp() -> bool {
    SNIPASTE_SKIN.load(Ordering::Relaxed)
}

pub fn set_sharp(sharp: bool) {
    SNIPASTE_SKIN.store(sharp, Ordering::Relaxed);
}

/// 统一圆角令牌：默认主题保持柔润圆角，Snipaste 主题全程 0px 锐利直角。
pub fn rad(radius: f32) -> gpui::Pixels {
    if is_sharp() { px(0.) } else { px(radius) }
}
pub fn rad_pill() -> gpui::Pixels {
    if is_sharp() { px(0.) } else { px(9999.) }
}

impl Theme {
    const DEFAULT_LIGHT: Self = Self {
        dark: false,
        rail: 0xedf4fc,
        paper: 0xf7faff,
        surface: 0xffffff,
        preview_surface: 0xe5f1ff,
        preview_outline: 0x94b9df,
        ink: 0x1b2432,
        muted: 0x5a687c,
        line: 0xd8e4f0,
        control: 0xe8f0f9,
        toggle_off: 0x9aa8ba,
        track: 0xe8f0f9,
        preview_shadow: 0x19375f20,
        highlighter_ink: 0x1b2432,
        segment_fill: 0xffffff,
        segment_ink: 0x1b2432,
        segment_outline: None,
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
    const DEFAULT_DARK: Self = Self {
        dark: true,
        rail: 0x141517,
        paper: 0x0f1012,
        surface: 0x1a1c1f,
        preview_surface: 0x29313a,
        preview_outline: 0x697f94,
        ink: 0xe0e2e6,
        muted: 0xa2a8b0,
        line: 0x33373d,
        control: 0x25282d,
        toggle_off: 0x666e79,
        track: 0x626b77,
        preview_shadow: 0x00000040,
        highlighter_ink: 0xfafafa,
        segment_fill: 0x334c64,
        segment_ink: 0xcee3fa,
        segment_outline: Some(0x8bb6df),
        hover: 0x343941,
        accent: 0x8bb6df,
        accent_hover: 0xa3c8e8,
        tint: 0x23364a,
        on_tint: 0xcee3fa,
        on_accent: 0x11273d,
        pink: 0xe7a6bf,
        pink_tint: 0x432737,
        on_pink_tint: 0xf8d2e1,
        green: 0x8eccab,
        green_tint: 0x1e382d,
        on_green_tint: 0xc0ead3,
        warn: 0xf3a086,
    };
    const SNIPASTE_LIGHT: Self = Self {
        dark: false,
        rail: 0xf2f4f7,
        paper: 0xf8f9fa,
        surface: 0xffffff,
        preview_surface: 0xe5effb,
        preview_outline: 0x86a8cc,
        ink: 0x242830,
        muted: 0x646e7d,
        line: 0xc8cdd4,
        control: 0xebeff3,
        toggle_off: 0x9aa8ba,
        track: 0xebeff3,
        preview_shadow: 0x19375f20,
        highlighter_ink: 0x242830,
        segment_fill: 0x2080f0,
        segment_ink: 0xffffff,
        segment_outline: None,
        hover: 0xe2ebf6,
        accent: 0x2080f0,
        accent_hover: 0x1870d8,
        tint: 0xe1eefd,
        on_tint: 0x145cb3,
        on_accent: 0xffffff,
        pink: 0xc94f6d,
        pink_tint: 0xfbe8ed,
        on_pink_tint: 0x7c233a,
        green: 0x249e56,
        green_tint: 0xe1f4e8,
        on_green_tint: 0x145c32,
        warn: 0xd63434,
    };
    const SNIPASTE_DARK: Self = Self {
        dark: true,
        rail: 0x1e2024,
        paper: 0x222428,
        surface: 0x2a2d33,
        preview_surface: 0x2c4057,
        preview_outline: 0x51769a,
        ink: 0xeceff4,
        muted: 0x9aa0ab,
        line: 0x424750,
        control: 0x333740,
        toggle_off: 0x526176,
        track: 0x333740,
        preview_shadow: 0x050b1640,
        highlighter_ink: 0xeceff4,
        segment_fill: 0x3b9eff,
        segment_ink: 0x0b1d30,
        segment_outline: None,
        hover: 0x3a404b,
        accent: 0x3b9eff,
        accent_hover: 0x57aeff,
        tint: 0x1d354d,
        on_tint: 0x9ad0ff,
        on_accent: 0x0b1d30,
        pink: 0xf07a94,
        pink_tint: 0x44232c,
        on_pink_tint: 0xffd1dc,
        green: 0x3ec477,
        green_tint: 0x1c3a29,
        on_green_tint: 0xa6efc4,
        warn: 0xf05252,
    };
    pub fn light() -> Self {
        if is_sharp() {
            Self::SNIPASTE_LIGHT
        } else {
            Self::DEFAULT_LIGHT
        }
    }
    pub fn dark() -> Self {
        if is_sharp() {
            Self::SNIPASTE_DARK
        } else {
            Self::DEFAULT_DARK
        }
    }
    pub fn system(a: WindowAppearance) -> Self {
        if matches!(a, WindowAppearance::Dark | WindowAppearance::VibrantDark) {
            Self::dark()
        } else {
            Self::light()
        }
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
        .rounded(rad(14.))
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
        .rounded(rad(9.))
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
    id: impl Into<SharedString>,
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
        .rounded(rad_pill())
        .h(px(28.))
        .px(px(13.))
        .bg(rgb(if primary { t.accent } else { t.control }))
        .when(is_sharp() && !primary, |s| s.border_color(rgb(t.line)))
        .hover(move |s| s.bg(rgb(if primary { t.accent_hover } else { t.hover })))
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
        .rounded(rad_pill())
        .hover(move |s| s.bg(rgb(t.hover)))
        .child(icon.draw(14., t.muted))
        .on_click(f)
}
pub fn cluster(t: Theme) -> Div {
    row()
        .flex_none()
        .bg(rgb(t.control))
        .p(px(2.))
        .rounded(rad_pill())
        .when(is_sharp(), |s| s.border_1().border_color(rgb(t.line)))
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
        .rounded(rad_pill())
        .when(on, |s| {
            let s = s
                .bg(rgb(t.segment_fill))
                .when(!is_sharp(), |s| s.shadow_sm());
            if let Some(outline) = t.segment_outline {
                // 占用已有边框，键盘聚焦时再提亮，保持选中和焦点可区分。
                s.border_color(rgb(outline))
                    .focus(move |s| s.border_color(rgb(t.on_tint)))
            } else {
                s
            }
        })
        .when(!on, |s| s.hover(move |s| s.bg(rgb(t.hover))))
        .child(text(name, 12., if on { t.segment_ink } else { t.muted }).whitespace_nowrap())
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
        .rounded(rad_pill())
        .child(
            row()
                .w(px(36.))
                .h(px(20.))
                .px(px(2.))
                .rounded(rad_pill())
                .bg(rgb(if on { t.accent } else { t.toggle_off }))
                .when(on, |s| s.justify_end())
                .child(div().size(px(15.)).rounded(rad_pill()).bg(rgb(if on {
                    t.on_accent
                } else {
                    0xffffff
                }))),
        )
        .on_click(f)
}

#[cfg(test)]
mod tests {
    use super::Theme;

    #[test]
    fn only_default_dark_separates_selected_segments_and_tracks_from_controls() {
        let dark = Theme::DEFAULT_DARK;
        assert_eq!(dark.segment_outline, Some(dark.accent));
        assert_ne!(dark.segment_fill, dark.control);
        assert_ne!(dark.track, dark.control);
        assert_ne!(dark.preview_outline, dark.preview_surface);
        assert_ne!(dark.warn, dark.pink);

        let light = Theme::DEFAULT_LIGHT;
        assert_eq!(
            (light.segment_fill, light.segment_ink),
            (light.surface, light.ink)
        );
        for classic in [Theme::SNIPASTE_LIGHT, Theme::SNIPASTE_DARK] {
            assert_eq!(
                (classic.segment_fill, classic.segment_ink),
                (classic.accent, classic.on_accent)
            );
        }
        for t in [light, Theme::SNIPASTE_LIGHT, Theme::SNIPASTE_DARK] {
            assert_eq!(t.segment_outline, None);
            assert_eq!(t.track, t.control);
            assert_eq!(t.highlighter_ink, t.ink);
        }
    }
}
