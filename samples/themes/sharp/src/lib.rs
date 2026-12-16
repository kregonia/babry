//! 直角极简测试 HUD 主题（`BabryHudV1`）。
//!
//! 特点：
//! - 0px 全直角几何，无阴影外扩（`shadow_margin = 0.0`）
//! - 不透明高对比纯色底（`needs_backdrop = false`，完全跳过背景采样与模糊）
//! - 青绿强调色边框 + 选中工具底部 2px 指示条 + 方形色块与滑块
use babry_hud_protocol::{
    BABRY_HUD_ABI_VERSION, BabryHudV1, HUD_ACTION_BLANK, HUD_ACTION_CANCEL, HUD_ACTION_COLOR,
    HUD_ACTION_COPY, HUD_ACTION_DISMISS, HUD_ACTION_EFFECT, HUD_ACTION_GRIP, HUD_ACTION_LONGSHOT,
    HUD_ACTION_NUMBER, HUD_ACTION_OCR, HUD_ACTION_OPEN, HUD_ACTION_PICKER,
    HUD_ACTION_PIN, HUD_ACTION_PRESET, HUD_ACTION_REDO, HUD_ACTION_SAVE, HUD_ACTION_SHAPE,
    HUD_ACTION_STRENGTH, HUD_ACTION_STRENGTH_NUMBER, HUD_ACTION_TOOL, HUD_ACTION_UNDO,
    HUD_ACTION_WIDTH, HUD_FIELD_HEX, HUD_FIELD_OPACITY, HUD_MENU_COLORS, HUD_MENU_EFFECTS,
    HUD_MENU_NONE, HUD_MENU_SHAPES, HUD_NOTICE_ERROR, HUD_NOTICE_SUCCESS, HUD_PICK_ADJUST,
    HUD_PICK_BACKGROUND, HUD_PICK_COPY, HUD_PICK_INPUT, HUD_PICK_RECENT, HUD_PICK_SAMPLE,
    HUD_PICK_SWATCH, HUD_PICK_TAB, HUD_TRACK_ALPHA, HUD_TRACK_HUE, HUD_TRACK_SV, HUD_VERB_CLOSE,
    HUD_VERB_CUBIC_TO, HUD_VERB_LINE_TO, HUD_VERB_MOVE_TO, HUD_VERB_QUAD_TO, HudActionC,
    HudBackdropC, HudCanvasC, HudFontApiC, HudHsv, HudPathVerbC, HudPointD, HudPointF, HudRectF,
    HudRgba, HudSizeF, HudSizeU, HudStateC, HudStrC, HudToolRangeC,
};
use core::ffi::c_void;
use std::sync::OnceLock;
use svgtypes::{SimplePathSegment, SimplifyingPathParser};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder,
    PixmapMut, Point, Rect, SpreadMode, Stroke, Transform,
};

mod icons;

type ColorValue = [u8; 4];
const WHITE: ColorValue = [255, 255, 255, 255];

const QUICK_COLORS: [ColorValue; 5] = [
    [255, 59, 48, 255],
    [255, 214, 10, 255],
    [10, 132, 255, 255],
    [52, 199, 89, 255],
    WHITE,
];

const fn rgb(hex: u32) -> ColorValue {
    let [_, r, g, b] = hex.to_be_bytes();
    [r, g, b, 255]
}

const SWATCHES: [ColorValue; 32] = [
    rgb(0xffb9b4),
    rgb(0xffd2a3),
    rgb(0xffec96),
    rgb(0xa7ebc1),
    rgb(0x95e4ee),
    rgb(0xa3d5ff),
    rgb(0xc5baff),
    rgb(0xf6b0dc),
    rgb(0xff3b30),
    rgb(0xff9500),
    rgb(0xffd60a),
    rgb(0x34c759),
    rgb(0x00bfce),
    rgb(0x0a84ff),
    rgb(0x8055f2),
    rgb(0xf63c92),
    rgb(0xb51f35),
    rgb(0xc45c13),
    rgb(0x997200),
    rgb(0x13804b),
    rgb(0x087f8c),
    rgb(0x185abc),
    rgb(0x5932b4),
    rgb(0xb62072),
    rgb(0xffffff),
    rgb(0xe5e7eb),
    rgb(0xc5cad3),
    rgb(0x969ca8),
    rgb(0x636b77),
    rgb(0x424854),
    rgb(0x222732),
    rgb(0x000000),
];

struct Palette {
    bg: ColorValue,
    bg_alt: ColorValue,
    border: ColorValue,
    accent: ColorValue,
    accent_bg: ColorValue,
    ink: ColorValue,
    muted: ColorValue,
    hover: ColorValue,
    danger: ColorValue,
    snapped_bg: ColorValue,
    snapped_ink: ColorValue,
}

impl Palette {
    fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                bg: [22, 24, 28, 255],
                bg_alt: [32, 36, 42, 255],
                border: [72, 78, 90, 255],
                accent: [0, 224, 150, 255],
                accent_bg: [0, 224, 150, 36],
                ink: [242, 245, 250, 255],
                muted: [148, 156, 170, 255],
                hover: [52, 58, 68, 255],
                danger: [255, 86, 102, 255],
                snapped_bg: [0, 178, 118, 255],
                snapped_ink: [12, 22, 18, 255],
            }
        } else {
            Self {
                bg: [250, 251, 253, 255],
                bg_alt: [236, 240, 246, 255],
                border: [145, 154, 170, 255],
                accent: [0, 150, 110, 255],
                accent_bg: [0, 150, 110, 28],
                ink: [20, 24, 30, 255],
                muted: [102, 110, 124, 255],
                hover: [224, 232, 242, 255],
                danger: [216, 48, 68, 255],
                snapped_bg: [0, 150, 110, 255],
                snapped_ink: WHITE,
            }
        }
    }
}

fn snap(value: f32, grid: f32) -> f32 {
    if grid > 1.0 {
        (value / grid).round() * grid
    } else {
        value.round()
    }
}

fn from_hsv([h, s, v]: [f32; 3], a: u8) -> ColorValue {
    let f = |n: f32| {
        let k = (n + h / 60.) % 6.;
        (255. * v * (1. - s * k.min(4. - k).clamp(0., 1.))).round() as u8
    };
    [f(5.), f(3.), f(1.), a]
}

fn hex([r, g, b, _]: ColorValue) -> String {
    format!("{r:02X}{g:02X}{b:02X}")
}

fn opacity(a: u8) -> u32 {
    (u32::from(a) * 100 + 127) / 255
}

fn action_simple(kind: u8) -> HudActionC {
    HudActionC {
        kind,
        subkind: 0,
        _pad: [0; 2],
        u32_arg: 0,
        color_arg: HudRgba::default(),
    }
}

fn action_u32(kind: u8, u32_arg: u32) -> HudActionC {
    HudActionC {
        kind,
        subkind: 0,
        _pad: [0; 2],
        u32_arg,
        color_arg: HudRgba::default(),
    }
}

fn action_open(menu: u8) -> HudActionC {
    HudActionC {
        kind: HUD_ACTION_OPEN,
        subkind: menu,
        _pad: [0; 2],
        u32_arg: 0,
        color_arg: HudRgba::default(),
    }
}

fn action_color(c: ColorValue) -> HudActionC {
    HudActionC {
        kind: HUD_ACTION_COLOR,
        subkind: 0,
        _pad: [0; 2],
        u32_arg: 0,
        color_arg: HudRgba::from_array(c),
    }
}

fn active_slot(tool: u8, effect: u8) -> Option<usize> {
    match (tool, effect) {
        (2, _) => Some(0),
        (13, _) => Some(1),
        (14, _) => Some(2),
        (4, _) => Some(3),
        (5, _) => Some(4),
        (1, _) => Some(5),
        (10, _) => Some(6),
        (11, _) => Some(7),
        (8, 1) | (9, _) => Some(9),
        (8, _) => Some(8),
        (12, _) => Some(10),
        (7, _) => Some(11),
        _ => None,
    }
}

fn value_range(state: &HudStateC) -> HudToolRangeC {
    active_slot(state.tool, state.effect).map_or(state.tool_ranges[0], |i| state.tool_ranges[i])
}

fn current_value(state: &HudStateC) -> u32 {
    active_slot(state.tool, state.effect)
        .map_or(state.tool_ranges[0].default_val, |i| state.tool_values[i])
}

fn presets(tool: u8) -> [u32; 4] {
    if matches!(tool, 10 | 11) {
        [12, 18, 24, 36]
    } else {
        [2, 4, 8, 16]
    }
}

fn rect_rel(b: HudRectF, x: f32, y: f32, width: f32, height: f32) -> HudRectF {
    HudRectF {
        x: b.x + x,
        y: b.y + y,
        width,
        height,
    }
}

fn centered(b: HudRectF, size: f32) -> HudRectF {
    rect_rel(b, (b.width - size) / 2.0, (b.height - size) / 2.0, size, size)
}

#[derive(Clone)]
struct Slot {
    rect: HudRectF,
    action: HudActionC,
    icon: &'static str,
    chevron: Option<(HudRectF, u8)>,
}

struct Layout {
    bounds: HudRectF,
    grip: HudRectF,
    buttons: Vec<Slot>,
    dividers: Vec<f32>,
    shapes_anchor: f32,
    effects_anchor: f32,
    top_colors: bool,
    wrapped: bool,
}

impl Layout {
    fn params_y(&self) -> f32 {
        self.bounds.y + 42.0 + if self.wrapped { 38.0 } else { 0.0 }
    }

    fn color_box(&self, idx: usize) -> HudRectF {
        let (x, y, step) = if self.top_colors {
            (self.dividers[0] + 6.0, self.bounds.y + 5.0, 28.0)
        } else {
            (self.bounds.x + 258.0, self.params_y() + 2.0, 26.0)
        };
        HudRectF {
            x: x + idx as f32 * step,
            y,
            width: step,
            height: 28.0,
        }
    }

    fn preset_box(&self, i: usize) -> HudRectF {
        HudRectF {
            x: self.bounds.x + 12.0 + 26.0 * i as f32,
            y: self.params_y() + 2.0,
            width: 24.0,
            height: 26.0,
        }
    }
}

fn compute_layout(state: &HudStateC, screen: (u32, u32), sel: HudRectF) -> Layout {
    let mut items: Vec<Option<(HudActionC, &'static str, Option<u8>)>> = vec![
        Some((
            action_u32(HUD_ACTION_TOOL, 2),
            "shape-rectangle",
            Some(HUD_MENU_SHAPES),
        )),
        Some((action_u32(HUD_ACTION_TOOL, 1), "pen", None)),
        Some((action_u32(HUD_ACTION_TOOL, 10), "mark", None)),
        Some((action_u32(HUD_ACTION_TOOL, 11), "number", None)),
        Some((
            action_u32(HUD_ACTION_TOOL, 8),
            "effects",
            Some(HUD_MENU_EFFECTS),
        )),
        Some((action_u32(HUD_ACTION_TOOL, 12), "eraser", None)),
        Some((action_u32(HUD_ACTION_TOOL, 7), "highlight", None)),
        None,
        Some((action_simple(HUD_ACTION_UNDO), "undo", None)),
        Some((action_simple(HUD_ACTION_REDO), "redo", None)),
        None,
    ];
    if state.ocr_enabled {
        items.push(Some((action_simple(HUD_ACTION_OCR), "ocr", None)));
    }
    items.extend([
        Some((action_simple(HUD_ACTION_LONGSHOT), "longshot", None)),
        Some((action_simple(HUD_ACTION_PIN), "pin", None)),
        Some((action_simple(HUD_ACTION_SAVE), "save", None)),
        Some((action_simple(HUD_ACTION_COPY), "copy", None)),
        Some((action_simple(HUD_ACTION_CANCEL), "cancle", None)),
    ]);

    let pad_x = 6.0_f32;
    let grip_w = 18.0_f32;
    let btn = 30.0_f32;
    let chev = 12.0_f32;
    let gap = 2.0_f32;
    let div_w = 11.0_f32;

    let mut content_w = pad_x + grip_w + gap;
    for (i, item) in items.iter().enumerate() {
        match item {
            Some((_, _, m)) => {
                content_w += btn + if m.is_some() { chev } else { 0.0 };
                if i + 1 < items.len() && items[i + 1].is_some() {
                    content_w += gap;
                }
            }
            None => content_w += div_w,
        }
    }
    content_w += pad_x;

    let max_w = (screen.0 as f32 - 8.0).max(1.0);
    let palette_w = 28.0 * (QUICK_COLORS.len() + 1) as f32 + div_w;
    let top_colors = content_w + palette_w <= max_w;
    let width = (content_w + if top_colors { palette_w } else { 0.0 })
        .max(460.0)
        .min(max_w);
    let wrapped = content_w > max_w;
    let mut height = if state.tool == 0 {
        38.0
    } else if state.tool == 8 && state.effect == 1 {
        110.0
    } else {
        76.0
    };
    if wrapped {
        height += 38.0;
    }

    let (raw_x, raw_y) = if state.has_toolbar_position {
        (state.toolbar_position.x, state.toolbar_position.y)
    } else {
        let below = sel.y + sel.height + 6.0;
        let above = sel.y - height - 6.0;
        let y = if below + height + 4.0 <= screen.1 as f32 {
            below
        } else if above >= 4.0 {
            above
        } else {
            (sel.y + sel.height - height - 6.0).max(4.0)
        };
        (sel.x + (sel.width - width) * 0.5, y)
    };
    let bounds = HudRectF {
        x: snap(
            raw_x.clamp(4.0, (screen.0 as f32 - width - 4.0).max(4.0)),
            state.grid,
        ),
        y: snap(
            raw_y.clamp(4.0, (screen.1 as f32 - height - 4.0).max(4.0)),
            state.grid,
        ),
        width,
        height,
    };

    let grip = HudRectF {
        x: bounds.x + pad_x,
        y: bounds.y + 4.0,
        width: grip_w,
        height: btn,
    };
    let mut cursor = grip.x + grip.width + gap;
    let mut row_y = grip.y;
    let mut buttons = Vec::with_capacity(items.len());
    let mut dividers = Vec::new();
    let mut shapes_anchor = cursor;
    let mut effects_anchor = cursor;

    for (idx, item) in items.iter().enumerate() {
        match item {
            Some((action, icon, menu)) => {
                let rect = HudRectF {
                    x: cursor,
                    y: row_y,
                    width: btn,
                    height: btn,
                };
                let chevron = menu.map(|m| {
                    let cbox = HudRectF {
                        x: rect.x + rect.width,
                        y: rect.y,
                        width: chev,
                        height: btn,
                    };
                    if m == HUD_MENU_SHAPES {
                        shapes_anchor = rect.x;
                    } else if m == HUD_MENU_EFFECTS {
                        effects_anchor = rect.x;
                    }
                    (cbox, m)
                });
                cursor += btn + if chevron.is_some() { chev } else { 0.0 };
                if idx + 1 < items.len() && items[idx + 1].is_some() {
                    cursor += gap;
                }
                buttons.push(Slot {
                    rect,
                    action: *action,
                    icon,
                    chevron,
                });
            }
            None if wrapped && row_y == grip.y => {
                cursor = bounds.x + pad_x;
                row_y += 38.0;
            }
            None => {
                dividers.push(cursor + div_w * 0.5);
                cursor += div_w;
                if top_colors && dividers.len() == 1 {
                    cursor += palette_w;
                    dividers.push(cursor - div_w * 0.5);
                }
            }
        }
    }

    Layout {
        bounds,
        grip,
        buttons,
        dividers,
        shapes_anchor,
        effects_anchor,
        top_colors,
        wrapped,
    }
}

fn slider_rect(layout: &Layout, strength: bool) -> HudRectF {
    let b = layout.bounds;
    if strength {
        HudRectF {
            x: b.x + 62.0,
            y: layout.params_y() + 34.0,
            width: (b.width - 126.0).max(40.0),
            height: 26.0,
        }
    } else {
        let sx = if layout.top_colors {
            b.x + 124.0
        } else {
            b.x + 44.0
        };
        HudRectF {
            x: sx,
            y: layout.params_y() + 2.0,
            width: 120.0,
            height: 26.0,
        }
    }
}

fn number_rect(layout: &Layout, strength: bool) -> HudRectF {
    let s = slider_rect(layout, strength);
    HudRectF {
        x: s.x + s.width + 8.0,
        y: s.y,
        width: 44.0,
        height: 26.0,
    }
}

fn controls_from(state: &HudStateC, layout: &Layout) -> Vec<(HudRectF, HudActionC)> {
    let mut out = vec![(layout.grip, action_simple(HUD_ACTION_GRIP))];
    for slot in &layout.buttons {
        out.push((slot.rect, slot.action));
        if let Some((cb, m)) = slot.chevron {
            out.push((cb, action_open(m)));
        }
    }
    if state.tool != 0 || layout.top_colors {
        for (i, c) in QUICK_COLORS.into_iter().enumerate() {
            out.push((layout.color_box(i), action_color(c)));
        }
        out.push((
            layout.color_box(QUICK_COLORS.len()),
            action_open(HUD_MENU_COLORS),
        ));
    }
    if state.tool != 0 {
        if layout.top_colors {
            let range = value_range(state);
            for (i, n) in presets(state.tool).into_iter().enumerate() {
                if (range.min..=range.max).contains(&n) {
                    out.push((layout.preset_box(i), action_u32(HUD_ACTION_PRESET, n)));
                }
            }
        }
        out.push((slider_rect(layout, false), action_simple(HUD_ACTION_WIDTH)));
        out.push((number_rect(layout, false), action_simple(HUD_ACTION_NUMBER)));
        if state.tool == 8 && state.effect == 1 {
            out.push((slider_rect(layout, true), action_simple(HUD_ACTION_STRENGTH)));
            out.push((
                number_rect(layout, true),
                action_simple(HUD_ACTION_STRENGTH_NUMBER),
            ));
        }
    }
    out
}

fn menu_item_box(b: HudRectF, i: usize) -> HudRectF {
    HudRectF {
        x: b.x + 4.0,
        y: b.y + 4.0 + i as f32 * 30.0,
        width: b.width - 8.0,
        height: 30.0,
    }
}

fn picker_control(b: HudRectF, sub: u8, arg: u32) -> HudRectF {
    match (sub, arg) {
        (HUD_PICK_TAB, custom) => rect_rel(b, if custom != 0 { 134.0 } else { 12.0 }, 12.0, 120.0, 28.0),
        (HUD_PICK_SAMPLE, _) => rect_rel(b, 264.0, 12.0, 28.0, 28.0),
        (HUD_PICK_SWATCH, i) => rect_rel(
            b,
            12.0 + 35.0 * (i % 8) as f32,
            50.0 + 32.0 * (i / 8) as f32,
            32.0,
            28.0,
        ),
        (HUD_PICK_RECENT, i) => rect_rel(b, 70.0 + 31.0 * i as f32, 186.0, 28.0, 24.0),
        (HUD_PICK_ADJUST, 0) => rect_rel(b, 12.0, 50.0, 280.0, 100.0),
        (HUD_PICK_ADJUST, 1) => rect_rel(b, 12.0, 158.0, 280.0, 20.0),
        (HUD_PICK_INPUT, 1) => rect_rel(b, 12.0, 224.0, 96.0, 28.0),
        (HUD_PICK_COPY, _) => rect_rel(b, 108.0, 224.0, 28.0, 28.0),
        (HUD_PICK_ADJUST, 2) => rect_rel(b, 146.0, 224.0, 82.0, 28.0),
        (HUD_PICK_INPUT, 2) => rect_rel(b, 236.0, 224.0, 56.0, 28.0),
        _ => b,
    }
}

fn menu_box_impl(state: &HudStateC, screen: (u32, u32), sel: HudRectF, menu: u8) -> HudRectF {
    let layout = compute_layout(state, screen, sel);
    let bar = layout.bounds;
    let (ax, w, h) = match menu {
        HUD_MENU_SHAPES => (layout.shapes_anchor, 144.0, 158.0),
        HUD_MENU_EFFECTS => (layout.effects_anchor, 144.0, 68.0),
        HUD_MENU_COLORS => {
            let anchor = layout.color_box(QUICK_COLORS.len());
            (anchor.x + anchor.width * 0.5 - 152.0, 304.0, 264.0)
        }
        _ => return HudRectF::default(),
    };
    let above = bar.y - h - 4.0;
    let y = if above >= 4.0 {
        above
    } else {
        (bar.y + bar.height + 4.0).min((screen.1 as f32 - h - 4.0).max(4.0))
    };
    HudRectF {
        x: snap(ax.clamp(4.0, (screen.0 as f32 - w - 4.0).max(4.0)), state.grid),
        y: snap(y, state.grid),
        width: w,
        height: h,
    }
}

fn hit_impl(state: &HudStateC, screen: (u32, u32), sel: HudRectF, p: (f64, f64)) -> Option<HudActionC> {
    if !state.editing || state.picker_sampling {
        return None;
    }
    if state.menu != HUD_MENU_NONE {
        let m = menu_box_impl(state, screen, sel, state.menu);
        if !m.contains(p) {
            if state.menu != HUD_MENU_COLORS
                || !compute_layout(state, screen, sel).bounds.contains(p)
            {
                return Some(action_simple(HUD_ACTION_DISMISS));
            }
        } else if state.menu == HUD_MENU_COLORS {
            let fixed = [
                (HUD_PICK_TAB, 0u32),
                (HUD_PICK_TAB, 1),
                (HUD_PICK_SAMPLE, 0),
                (HUD_PICK_COPY, 0),
                (HUD_PICK_INPUT, u32::from(HUD_FIELD_HEX)),
                (HUD_PICK_INPUT, u32::from(HUD_FIELD_OPACITY)),
                (HUD_PICK_ADJUST, u32::from(HUD_TRACK_ALPHA)),
            ];
            let mut parts = fixed
                .into_iter()
                .chain((0..state.picker_recent_len as u32).map(|i| (HUD_PICK_RECENT, i)))
                .chain(
                    [u32::from(HUD_TRACK_SV), u32::from(HUD_TRACK_HUE)]
                        .into_iter()
                        .filter(|_| state.picker_custom)
                        .map(|t| (HUD_PICK_ADJUST, t)),
                )
                .chain(
                    (0..if state.picker_custom { 0 } else { SWATCHES.len() as u32 })
                        .map(|i| (HUD_PICK_SWATCH, i)),
                );
            let (sub, arg) = parts
                .find(|&(s, a)| picker_control(m, s, a).contains(p))
                .unwrap_or((HUD_PICK_BACKGROUND, 0));
            return Some(HudActionC {
                kind: HUD_ACTION_PICKER,
                subkind: sub,
                _pad: [0; 2],
                u32_arg: arg,
                color_arg: HudRgba::default(),
            });
        } else {
            let items: &[HudActionC] = if state.menu == HUD_MENU_SHAPES {
                &[
                    action_u32(HUD_ACTION_SHAPE, 2),
                    action_u32(HUD_ACTION_SHAPE, 14),
                    action_u32(HUD_ACTION_SHAPE, 13),
                    action_u32(HUD_ACTION_SHAPE, 4),
                    action_u32(HUD_ACTION_SHAPE, 5),
                ]
            } else {
                &[
                    action_u32(HUD_ACTION_EFFECT, 0),
                    action_u32(HUD_ACTION_EFFECT, 1),
                ]
            };
            for (i, act) in items.iter().enumerate() {
                if menu_item_box(m, i).contains(p) {
                    return Some(*act);
                }
            }
            return Some(action_simple(HUD_ACTION_BLANK));
        }
    }
    let layout = compute_layout(state, screen, sel);
    if !layout.bounds.contains(p) {
        return None;
    }
    for (r, act) in controls_from(state, &layout) {
        if r.contains(p) {
            return Some(act);
        }
    }
    Some(action_simple(HUD_ACTION_BLANK))
}

// ---------------------------------------------------------------------------
// 矢量绘制器（纯直角）
// ---------------------------------------------------------------------------

enum IconShape {
    Path(&'static str, f32),
    Circle(f32, f32, f32, f32),
    Rect(f32, f32, f32, f32, f32),
}

struct Icon {
    name: &'static str,
    paths: Vec<(Path, f32)>,
}

impl Icon {
    fn new(name: &'static str, shapes: &[IconShape]) -> Self {
        let paths = shapes
            .iter()
            .filter_map(|shape| match *shape {
                IconShape::Path(data, w) => parse_path(data).map(|p| (p, w)),
                IconShape::Circle(x, y, r, w) => {
                    let mut b = PathBuilder::new();
                    b.push_circle(x, y, r);
                    b.finish().map(|p| (p, w))
                }
                IconShape::Rect(x, y, rw, rh, w) => {
                    let mut b = PathBuilder::new();
                    if let Some(r) = Rect::from_xywh(x, y, rw, rh) {
                        b.push_rect(r);
                    }
                    b.finish().map(|p| (p, w))
                }
            })
            .collect();
        Self { name, paths }
    }
}

fn parse_path(data: &str) -> Option<Path> {
    let mut b = PathBuilder::new();
    for item in SimplifyingPathParser::from(data) {
        match item.ok()? {
            SimplePathSegment::MoveTo { x, y } => b.move_to(x as f32, y as f32),
            SimplePathSegment::LineTo { x, y } => b.line_to(x as f32, y as f32),
            SimplePathSegment::CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
            } => b.cubic_to(
                x1 as f32, y1 as f32, x2 as f32, y2 as f32, x as f32, y as f32,
            ),
            SimplePathSegment::Quadratic { x1, y1, x, y } => {
                b.quad_to(x1 as f32, y1 as f32, x as f32, y as f32)
            }
            SimplePathSegment::ClosePath => b.close(),
        }
    }
    b.finish()
}

fn paint(c: ColorValue) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], c[3]);
    p
}

fn measure_w(fonts: Option<&HudFontApiC>, s: &str, size: f32, wrap: f32) -> f32 {
    fonts.map_or(0.0, |api| {
        (api.measure)(api.ctx, HudStrC::from_str(s), size, wrap).width
    })
}

struct Painter<'a> {
    pm: PixmapMut<'a>,
    transform: Transform,
}

struct GlyphCtx<'a, 'b> {
    painter: &'a mut Painter<'b>,
    paint: Paint<'static>,
}

extern "C" fn glyph_sink(user_data: *mut c_void, verbs: *const HudPathVerbC, len: usize) {
    if user_data.is_null() || verbs.is_null() || len == 0 {
        return;
    }
    let ctx = unsafe { &mut *(user_data as *mut GlyphCtx<'_, '_>) };
    let slice = unsafe { core::slice::from_raw_parts(verbs, len) };
    let mut pb = PathBuilder::new();
    for v in slice {
        let p = v.points;
        match v.verb {
            HUD_VERB_MOVE_TO => pb.move_to(p[0], p[1]),
            HUD_VERB_LINE_TO => pb.line_to(p[0], p[1]),
            HUD_VERB_QUAD_TO => pb.quad_to(p[0], p[1], p[2], p[3]),
            HUD_VERB_CUBIC_TO => pb.cubic_to(p[0], p[1], p[2], p[3], p[4], p[5]),
            HUD_VERB_CLOSE => pb.close(),
            _ => {}
        }
    }
    if let Some(path) = pb.finish() {
        ctx.painter
            .pm
            .fill_path(&path, &ctx.paint, FillRule::Winding, ctx.painter.transform, None);
    }
}

impl Painter<'_> {
    fn rect(&mut self, b: HudRectF, c: ColorValue) {
        if let Some(r) = Rect::from_xywh(b.x, b.y, b.width, b.height) {
            self.pm.fill_rect(r, &paint(c), self.transform, None);
        }
    }

    fn border(&mut self, b: HudRectF, c: ColorValue, w: f32) {
        if let Some(r) = Rect::from_xywh(b.x + w * 0.5, b.y + w * 0.5, (b.width - w).max(0.0), (b.height - w).max(0.0)) {
            let mut pb = PathBuilder::new();
            pb.push_rect(r);
            if let Some(path) = pb.finish() {
                self.pm.stroke_path(
                    &path,
                    &paint(c),
                    &Stroke {
                        width: w,
                        ..Stroke::default()
                    },
                    self.transform,
                    None,
                );
            }
        }
    }

    fn panel(&mut self, b: HudRectF, pal: &Palette) {
        self.rect(b, pal.bg);
        self.border(b, pal.border, 1.0);
    }

    fn ramp(&mut self, b: HudRectF, vertical: bool, colors: &[ColorValue]) {
        let Some(r) = Rect::from_xywh(b.x, b.y, b.width, b.height) else {
            return;
        };
        let end = if vertical {
            Point::from_xy(b.x, b.y + b.height)
        } else {
            Point::from_xy(b.x + b.width, b.y)
        };
        let stops = colors
            .iter()
            .enumerate()
            .map(|(i, &[r, g, b, a])| {
                GradientStop::new(
                    i as f32 / (colors.len() - 1) as f32,
                    Color::from_rgba8(r, g, b, a),
                )
            })
            .collect();
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(b.x, b.y),
            end,
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            self.pm.fill_rect(
                r,
                &Paint {
                    shader,
                    ..Paint::default()
                },
                self.transform,
                None,
            );
        }
    }

    fn text(
        &mut self,
        fonts: Option<&HudFontApiC>,
        s: &str,
        x: f32,
        y: f32,
        size: f32,
        c: ColorValue,
    ) {
        let Some(api) = fonts else {
            return;
        };
        let mut ctx = GlyphCtx {
            painter: self,
            paint: paint(c),
        };
        (api.outline)(
            api.ctx,
            HudStrC::from_str(s),
            x,
            y,
            size,
            1000.0,
            glyph_sink,
            &mut ctx as *mut _ as *mut c_void,
        );
    }

    fn icon(&mut self, name: &str, b: HudRectF, c: ColorValue) {
        static ICONS: OnceLock<Vec<Icon>> = OnceLock::new();
        let Some(icon) = ICONS
            .get_or_init(icons::definitions)
            .iter()
            .find(|ic| ic.name == name)
        else {
            return;
        };
        let local = Transform::from_scale(b.width / 24.0, b.height / 24.0)
            .post_translate(b.x, b.y)
            .post_concat(self.transform);
        for (path, w) in &icon.paths {
            if *w > 0.0 {
                self.pm.stroke_path(
                    path,
                    &paint(c),
                    &Stroke {
                        width: *w,
                        line_cap: LineCap::Square,
                        line_join: LineJoin::Miter,
                        ..Stroke::default()
                    },
                    local,
                    None,
                );
            } else {
                self.pm
                    .fill_path(path, &paint(c), FillRule::Winding, local, None);
            }
        }
    }
}

unsafe fn painter_from(canvas: *mut HudCanvasC) -> Option<Painter<'static>> {
    if canvas.is_null() {
        return None;
    }
    let c = unsafe { &mut *canvas };
    if c.data.is_null() || c.width == 0 || c.height == 0 {
        return None;
    }
    let bytes = unsafe { core::slice::from_raw_parts_mut(c.data, c.len) };
    let pm = PixmapMut::from_bytes(bytes, c.width, c.height)?;
    let transform = Transform::from_row(c.sx, c.kx, c.ky, c.sy, c.tx, c.ty);
    Some(Painter { pm, transform })
}

// ---------------------------------------------------------------------------
// BabryHudV1 虚表实现
// ---------------------------------------------------------------------------

extern "C" fn s_shadow_margin() -> f32 {
    0.0
}

extern "C" fn s_needs_backdrop() -> bool {
    false
}

extern "C" fn s_selection_border(dark: bool) -> HudRgba {
    HudRgba::from_array(Palette::for_mode(dark).accent)
}

extern "C" fn s_handle_boxes(s: HudRectF, out: *mut HudRectF) {
    if out.is_null() {
        return;
    }
    let (r, b) = (s.x + s.width, s.y + s.height);
    let boxes = [(s.x, s.y), (r, s.y), (r, b), (s.x, b)].map(|(x, y)| HudRectF {
        x: x - 4.0,
        y: y - 4.0,
        width: 8.0,
        height: 8.0,
    });
    for (i, rect) in boxes.into_iter().enumerate() {
        unsafe { *out.add(i) = rect };
    }
}

extern "C" fn s_toolbar_bounds(st: *const HudStateC, scr: HudSizeU, sel: HudRectF) -> HudRectF {
    let Some(st) = (unsafe { st.as_ref() }) else {
        return HudRectF::default();
    };
    compute_layout(st, (scr.width, scr.height), sel).bounds
}

extern "C" fn s_menu_bounds(
    st: *const HudStateC,
    scr: HudSizeU,
    sel: HudRectF,
    menu: u8,
) -> HudRectF {
    let Some(st) = (unsafe { st.as_ref() }) else {
        return HudRectF::default();
    };
    menu_box_impl(st, (scr.width, scr.height), sel, menu)
}

extern "C" fn s_hit_test(
    st: *const HudStateC,
    scr: HudSizeU,
    sel: HudRectF,
    pt: HudPointD,
    out: *mut HudActionC,
) -> bool {
    let Some(st) = (unsafe { st.as_ref() }) else {
        return false;
    };
    match hit_impl(st, (scr.width, scr.height), sel, (pt.x, pt.y)) {
        Some(act) => {
            if !out.is_null() {
                unsafe { *out = act };
            }
            true
        }
        None => false,
    }
}

extern "C" fn s_slider_value(
    st: *const HudStateC,
    scr: HudSizeU,
    sel: HudRectF,
    pt: HudPointD,
    strength: bool,
) -> u32 {
    let Some(st) = (unsafe { st.as_ref() }) else {
        return 1;
    };
    let layout = compute_layout(st, (scr.width, scr.height), sel);
    let r = slider_rect(&layout, strength);
    let range = if strength {
        st.blur_strength_range
    } else {
        value_range(st)
    };
    let frac = ((pt.x as f32 - r.x) / r.width.max(1.0)).clamp(0.0, 1.0);
    if range.max <= range.min {
        range.min
    } else {
        (range.min as f32 + frac * (range.max - range.min) as f32)
            .round()
            .clamp(range.min as f32, range.max as f32) as u32
    }
}

extern "C" fn s_adjust_color(
    st: *const HudStateC,
    b: HudRectF,
    track: u8,
    pt: HudPointD,
    out_hsv: *mut HudHsv,
    out_color: *mut HudRgba,
) {
    let Some(st) = (unsafe { st.as_ref() }) else {
        return;
    };
    let r = picker_control(b, HUD_PICK_ADJUST, u32::from(track));
    let x = ((pt.x as f32 - r.x) / r.width.max(1.0)).clamp(0.0, 1.0);
    let mut hsv = st.picker_hsv.to_array();
    let mut c = st.color.to_array();
    match track {
        HUD_TRACK_SV => {
            hsv[1] = x;
            hsv[2] = 1.0 - ((pt.y as f32 - r.y) / r.height.max(1.0)).clamp(0.0, 1.0);
            c = from_hsv(hsv, c[3]);
        }
        HUD_TRACK_HUE => {
            hsv[0] = 360.0 * x;
            c = from_hsv(hsv, c[3]);
        }
        HUD_TRACK_ALPHA => c[3] = (255.0 * x).round() as u8,
        _ => {}
    }
    if !out_hsv.is_null() {
        unsafe { *out_hsv = HudHsv::from_array(hsv) };
    }
    if !out_color.is_null() {
        unsafe { *out_color = HudRgba::from_array(c) };
    }
}

extern "C" fn s_tooltip_query(
    st: *const HudStateC,
    scr: HudSizeU,
    sel: HudRectF,
    fonts: *const HudFontApiC,
    out_bounds: *mut HudRectF,
    out_buf: *mut u8,
    out_cap: usize,
    out_len: *mut usize,
) -> bool {
    let Some(st) = (unsafe { st.as_ref() }) else {
        return false;
    };
    if !st.editing || st.menu != HUD_MENU_NONE || st.picker_sampling || st.number_input_active != 0
    {
        return false;
    }
    let Some(hovered) = hit_impl(st, (scr.width, scr.height), sel, (st.pointer.x, st.pointer.y))
    else {
        return false;
    };
    let text = match (hovered.kind, hovered.subkind, hovered.u32_arg) {
        (HUD_ACTION_TOOL, _, 2) => "形状",
        (HUD_ACTION_OPEN, HUD_MENU_SHAPES, _) => "切换形状",
        (HUD_ACTION_TOOL, _, 1) => "画笔",
        (HUD_ACTION_TOOL, _, 10) => "文字",
        (HUD_ACTION_TOOL, _, 11) => "序号",
        (HUD_ACTION_TOOL, _, 8) => "马赛克 / 模糊",
        (HUD_ACTION_OPEN, HUD_MENU_EFFECTS, _) => "切换效果",
        (HUD_ACTION_TOOL, _, 12) => "橡皮擦",
        (HUD_ACTION_TOOL, _, 7) => "荧光笔",
        (HUD_ACTION_UNDO, _, _) => "撤销 (Ctrl+Z)",
        (HUD_ACTION_REDO, _, _) => "重做 (Ctrl+Shift+Z)",
        (HUD_ACTION_OCR, _, _) => "OCR 识别",
        (HUD_ACTION_LONGSHOT, _, _) => "长截图",
        (HUD_ACTION_PIN, _, _) => "贴图",
        (HUD_ACTION_SAVE, _, _) => "保存 (Ctrl+S)",
        (HUD_ACTION_COPY, _, _) => "复制 (Ctrl+C)",
        (HUD_ACTION_CANCEL, _, _) => "取消 (Esc)",
        (HUD_ACTION_GRIP, _, _) => "拖动",
        (HUD_ACTION_OPEN, HUD_MENU_COLORS, _) => "更多颜色",
        _ => return false,
    };
    let layout = compute_layout(st, (scr.width, scr.height), sel);
    let Some((anchor, _)) = controls_from(st, &layout)
        .into_iter()
        .find(|(_, a)| *a == hovered)
    else {
        return false;
    };
    let tw = measure_w(unsafe { fonts.as_ref() }, text, 11.5, f32::INFINITY);
    let w = (tw + 14.0).ceil();
    let h = 22.0;
    let x = snap(
        (anchor.x + anchor.width * 0.5 - w * 0.5).clamp(4.0, (scr.width as f32 - w - 4.0).max(4.0)),
        st.grid,
    );
    let above = layout.bounds.y - h - 4.0;
    let y = if above >= 4.0 {
        above
    } else {
        (layout.bounds.y + layout.bounds.height + 4.0).min((scr.height as f32 - h - 4.0).max(4.0))
    };
    if !out_bounds.is_null() {
        unsafe {
            *out_bounds = HudRectF {
                x,
                y: snap(y, st.grid),
                width: w,
                height: h,
            }
        };
    }
    let bytes = text.as_bytes();
    let n = bytes.len().min(out_cap);
    if !out_buf.is_null() && n > 0 {
        unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), out_buf, n) };
    }
    if !out_len.is_null() {
        unsafe { *out_len = n };
    }
    true
}

extern "C" fn s_label_box(
    s: HudRectF,
    text: HudStrC,
    fonts: *const HudFontApiC,
    grid: f32,
) -> HudRectF {
    let w = (measure_w(unsafe { fonts.as_ref() }, unsafe { text.as_str() }, 11.5, 420.0) + 16.0)
        .max(84.0)
        .ceil();
    let y = if s.y >= 28.0 { s.y - 24.0 } else { s.y + 4.0 };
    HudRectF {
        x: snap(s.x.max(4.0), grid),
        y: snap(y.max(4.0), grid),
        width: w,
        height: 22.0,
    }
}

extern "C" fn s_selection_label_box(
    st: *const HudStateC,
    s: HudRectF,
    text: HudStrC,
    fonts: *const HudFontApiC,
    scr: HudSizeU,
) -> HudRectF {
    let mut b = s_label_box(s, text, fonts, unsafe { st.as_ref() }.map_or(1.0, |s| s.grid));
    b.x = b.x.clamp(4.0, (scr.width as f32 - b.width - 4.0).max(4.0));
    b.y = b.y.clamp(4.0, (scr.height as f32 - b.height - 4.0).max(4.0));
    b
}

extern "C" fn s_banner_box(
    scr: HudSizeU,
    text: HudStrC,
    fonts: *const HudFontApiC,
    grid: f32,
) -> HudRectF {
    let tw = measure_w(unsafe { fonts.as_ref() }, unsafe { text.as_str() }, 12.0, 500.0);
    let w = (tw + 36.0)
        .clamp(180.0, 520.0)
        .min((scr.width as f32 - 8.0).max(120.0));
    HudRectF {
        x: snap(((scr.width as f32 - w) * 0.5).max(4.0), grid),
        y: snap(14.0, grid),
        width: w,
        height: 32.0,
    }
}

extern "C" fn s_error_box(scr: HudSizeU, grid: f32) -> HudRectF {
    let w = 480.0_f32.min((scr.width as f32 - 8.0).max(120.0));
    HudRectF {
        x: snap(((scr.width as f32 - w) * 0.5).max(4.0), grid),
        y: snap(14.0, grid),
        width: w,
        height: 32.0,
    }
}

extern "C" fn s_context_menu_size(items: usize) -> HudSizeF {
    HudSizeF {
        width: 148.0,
        height: 8.0 + 28.0 * items as f32,
    }
}

extern "C" fn s_context_item_box(i: usize) -> HudRectF {
    HudRectF {
        x: 4.0,
        y: 4.0 + 28.0 * i as f32,
        width: 140.0,
        height: 28.0,
    }
}

extern "C" fn s_context_hit(items: usize, pt: HudPointD) -> usize {
    (0..items)
        .find(|&i| s_context_item_box(i).contains((pt.x, pt.y)))
        .unwrap_or(usize::MAX)
}

extern "C" fn s_draw_panel(
    canvas: *mut HudCanvasC,
    b: HudRectF,
    _radius: f32,
    dark: bool,
    _bg: *const HudBackdropC,
) -> bool {
    let Some(mut p) = (unsafe { painter_from(canvas) }) else {
        return false;
    };
    let pal = Palette::for_mode(dark);
    p.panel(b, &pal);
    true
}

extern "C" fn s_draw_handle(canvas: *mut HudCanvasC, b: HudRectF, dark: bool) -> bool {
    let Some(mut p) = (unsafe { painter_from(canvas) }) else {
        return false;
    };
    let pal = Palette::for_mode(dark);
    p.rect(b, pal.accent);
    p.border(b, if dark { [12, 16, 18, 255] } else { WHITE }, 1.0);
    true
}

extern "C" fn s_draw_label(
    canvas: *mut HudCanvasC,
    b: HudRectF,
    text: HudStrC,
    fonts: *const HudFontApiC,
    _bg: *const HudBackdropC,
    dark: bool,
    snapped: bool,
) -> bool {
    let Some(mut p) = (unsafe { painter_from(canvas) }) else {
        return false;
    };
    let pal = Palette::for_mode(dark);
    if snapped {
        p.rect(b, pal.snapped_bg);
        p.border(b, pal.accent, 1.0);
        p.text(
            unsafe { fonts.as_ref() },
            unsafe { text.as_str() },
            b.x + 8.0,
            b.y + 4.0,
            11.5,
            pal.snapped_ink,
        );
    } else {
        p.panel(b, &pal);
        p.text(
            unsafe { fonts.as_ref() },
            unsafe { text.as_str() },
            b.x + 8.0,
            b.y + 4.0,
            11.5,
            pal.ink,
        );
    }
    true
}

extern "C" fn s_draw_notice(
    canvas: *mut HudCanvasC,
    b: HudRectF,
    msg: HudStrC,
    kind: u8,
    fonts: *const HudFontApiC,
    _bg: *const HudBackdropC,
    dark: bool,
) -> bool {
    let Some(mut p) = (unsafe { painter_from(canvas) }) else {
        return false;
    };
    let pal = Palette::for_mode(dark);
    p.panel(b, &pal);
    let bar_color = match kind {
        HUD_NOTICE_ERROR => pal.danger,
        HUD_NOTICE_SUCCESS => pal.accent,
        _ => [80, 160, 255, 255],
    };
    p.rect(
        HudRectF {
            x: b.x,
            y: b.y,
            width: 4.0,
            height: b.height,
        },
        bar_color,
    );
    p.text(
        unsafe { fonts.as_ref() },
        unsafe { msg.as_str() },
        b.x + 14.0,
        b.y + 8.0,
        12.0,
        pal.ink,
    );
    true
}

extern "C" fn s_draw_tooltip(
    canvas: *mut HudCanvasC,
    b: HudRectF,
    label: HudStrC,
    fonts: *const HudFontApiC,
    _bg: *const HudBackdropC,
    dark: bool,
) -> bool {
    let Some(mut p) = (unsafe { painter_from(canvas) }) else {
        return false;
    };
    let pal = Palette::for_mode(dark);
    p.panel(b, &pal);
    p.text(
        unsafe { fonts.as_ref() },
        unsafe { label.as_str() },
        b.x + 7.0,
        b.y + 4.0,
        11.5,
        pal.ink,
    );
    true
}

extern "C" fn s_draw_context_menu(
    canvas: *mut HudCanvasC,
    origin: HudPointF,
    items_ptr: *const HudStrC,
    items_len: usize,
    hover: usize,
    danger: usize,
    fonts: *const HudFontApiC,
    dark: bool,
) -> bool {
    let Some(mut p) = (unsafe { painter_from(canvas) }) else {
        return false;
    };
    let items = if items_len == 0 || items_ptr.is_null() {
        &[][..]
    } else {
        unsafe { core::slice::from_raw_parts(items_ptr, items_len) }
    };
    let pal = Palette::for_mode(dark);
    let sz = s_context_menu_size(items.len());
    p.panel(
        HudRectF {
            x: origin.x,
            y: origin.y,
            width: sz.width,
            height: sz.height,
        },
        &pal,
    );
    for (i, s) in items.iter().enumerate() {
        let mut r = s_context_item_box(i);
        r.x += origin.x;
        r.y += origin.y;
        if hover == i {
            p.rect(r, pal.hover);
        }
        p.text(
            unsafe { fonts.as_ref() },
            unsafe { s.as_str() },
            r.x + 10.0,
            r.y + 6.5,
            12.5,
            if danger == i { pal.danger } else { pal.ink },
        );
    }
    true
}

fn draw_square_swatch(p: &mut Painter<'_>, r: HudRectF, c: ColorValue, current: ColorValue, pal: &Palette) {
    let sq = centered(r, 16.0);
    p.rect(sq, c);
    p.border(sq, pal.border, 1.0);
    if current[..3] == c[..3] {
        p.border(sq.inset(-2.0), pal.accent, 1.5);
    }
}

fn draw_sharp_slider(p: &mut Painter<'_>, b: HudRectF, val: f32, min: f32, max: f32, pal: &Palette) {
    let frac = if max <= min {
        0.5
    } else {
        ((val - min) / (max - min)).clamp(0.0, 1.0)
    };
    let mid_y = b.y + b.height * 0.5;
    p.rect(
        HudRectF {
            x: b.x,
            y: mid_y - 1.5,
            width: b.width,
            height: 3.0,
        },
        pal.bg_alt,
    );
    p.rect(
        HudRectF {
            x: b.x,
            y: mid_y - 1.5,
            width: b.width * frac,
            height: 3.0,
        },
        pal.accent,
    );
    let kx = b.x + b.width * frac - 4.0;
    let knob = HudRectF {
        x: kx,
        y: mid_y - 6.0,
        width: 8.0,
        height: 12.0,
    };
    p.rect(knob, pal.bg);
    p.border(knob, pal.accent, 1.5);
}

extern "C" fn s_draw_toolbar(
    canvas: *mut HudCanvasC,
    logical: HudSizeU,
    sel: HudRectF,
    st: *const HudStateC,
    fonts: *const HudFontApiC,
    _bg: *const HudBackdropC,
) -> bool {
    let Some(st) = (unsafe { st.as_ref() }) else {
        return false;
    };
    let Some(mut p) = (unsafe { painter_from(canvas) }) else {
        return false;
    };
    let fonts_ref = unsafe { fonts.as_ref() };
    let pal = Palette::for_mode(st.dark);
    let screen = (logical.width, logical.height);
    let layout = compute_layout(st, screen, sel);
    let b = layout.bounds;
    p.panel(b, &pal);
    // 顶部 2px 青绿强调边线，一目了然与默认磨砂风格区分开。
    p.rect(
        HudRectF {
            x: b.x,
            y: b.y,
            width: b.width,
            height: 2.0,
        },
        pal.accent,
    );

    let hovered = hit_impl(st, screen, sel, (st.pointer.x, st.pointer.y));
    if hovered == Some(action_simple(HUD_ACTION_GRIP)) {
        p.rect(layout.grip, pal.hover);
    }
    p.icon("grip", centered(layout.grip, 16.0), pal.muted);

    for slot in &layout.buttons {
        let selected = match (slot.action.kind, slot.action.u32_arg) {
            (HUD_ACTION_TOOL, 2) => matches!(st.tool, 2 | 4 | 5 | 13 | 14),
            (HUD_ACTION_TOOL, t) => u32::from(st.tool) == t,
            (HUD_ACTION_LONGSHOT, _) => st.longshot || st.trim_state == 2,
            (HUD_ACTION_OCR, _) => st.ocr_busy,
            _ => false,
        };
        let full = match slot.chevron {
            Some((cb, _)) => HudRectF {
                x: slot.rect.x,
                y: slot.rect.y,
                width: slot.rect.width + cb.width,
                height: slot.rect.height,
            },
            None => slot.rect,
        };
        let is_hover = hovered == Some(slot.action)
            || slot.chevron.is_some_and(|(_, m)| hovered == Some(action_open(m)));
        if selected {
            p.rect(
                full,
                if slot.action.kind == HUD_ACTION_LONGSHOT && st.longshot {
                    pal.danger
                } else {
                    pal.accent_bg
                },
            );
            p.rect(
                HudRectF {
                    x: full.x,
                    y: full.y + full.height - 2.0,
                    width: full.width,
                    height: 2.0,
                },
                if slot.action.kind == HUD_ACTION_LONGSHOT && st.longshot {
                    WHITE
                } else {
                    pal.accent
                },
            );
        } else if is_hover {
            p.rect(full, pal.hover);
        }

        let icon_name = match (slot.action.kind, slot.action.u32_arg) {
            (HUD_ACTION_TOOL, 2) => match st.shape {
                14 => "shape-circle",
                13 => "shape-square",
                4 => "shape-line",
                5 => "shape-arrow",
                _ => slot.icon,
            },
            (HUD_ACTION_TOOL, 8) if st.effect == 1 => "blur",
            (HUD_ACTION_LONGSHOT, _) if st.longshot => "longshot-stop",
            (HUD_ACTION_LONGSHOT, _) if st.trim_state != 0 => "crop",
            _ => slot.icon,
        };
        let fg = if slot.action.kind == HUD_ACTION_CANCEL {
            pal.danger
        } else if selected {
            if slot.action.kind == HUD_ACTION_LONGSHOT && st.longshot {
                WHITE
            } else {
                pal.accent
            }
        } else {
            pal.ink
        };
        p.icon(icon_name, centered(slot.rect, 20.0), fg);
        if let Some((cb, _)) = slot.chevron {
            p.icon("chevron", centered(cb, 11.0), if selected { pal.accent } else { pal.muted });
        }
    }

    for x in &layout.dividers {
        p.rect(
            HudRectF {
                x: *x,
                y: b.y + 8.0,
                width: 1.0,
                height: 22.0,
            },
            pal.border,
        );
    }

    let current_color = st.color.to_array();
    if st.tool != 0 || layout.top_colors {
        for (i, c) in QUICK_COLORS.into_iter().enumerate() {
            draw_square_swatch(&mut p, layout.color_box(i), c, current_color, &pal);
        }
        let more = layout.color_box(QUICK_COLORS.len());
        if st.menu == HUD_MENU_COLORS || more.contains((st.pointer.x, st.pointer.y)) {
            p.rect(more, pal.hover);
        }
        let sq = centered(more, 16.0);
        p.ramp(sq, false, &[rgb(0xff3b30), rgb(0xffd60a), rgb(0x34c759), rgb(0x0a84ff), rgb(0xaf52de)]);
        p.border(sq, pal.border, 1.0);
    }

    if st.tool != 0 {
        let py = layout.params_y();
        p.rect(
            HudRectF {
                x: b.x + 1.0,
                y: py - 3.0,
                width: b.width - 2.0,
                height: 1.0,
            },
            pal.border,
        );
        let range = value_range(st);
        let val = current_value(st);
        if layout.top_colors {
            for (i, n) in presets(st.tool).into_iter().enumerate() {
                let r = layout.preset_box(i);
                let active = val == n;
                if active {
                    p.rect(r, pal.accent_bg);
                    p.border(r, pal.accent, 1.0);
                }
                let s = 4.0 + i as f32 * 2.5;
                p.rect(centered(r, s), if active { pal.accent } else { pal.ink });
            }
        } else {
            p.text(
                fonts_ref,
                if matches!(st.tool, 10 | 11) { "字号" } else { "粗细" },
                b.x + 10.0,
                py + 7.0,
                11.5,
                pal.muted,
            );
        }
        draw_sharp_slider(&mut p, slider_rect(&layout, false), val as f32, range.min as f32, range.max as f32, &pal);
        let num_box = number_rect(&layout, false);
        p.rect(num_box, pal.bg_alt);
        p.border(num_box, if st.number_input_active == 1 { pal.accent } else { pal.border }, 1.0);
        let num_str = if st.number_input_active == 1 {
            unsafe { st.number_input_text.as_str() }.to_owned()
        } else {
            val.to_string()
        };
        let nw = measure_w(fonts_ref, &num_str, 11.5, num_box.width);
        p.text(fonts_ref, &num_str, num_box.x + (num_box.width - nw) * 0.5, num_box.y + 6.0, 11.5, pal.ink);

        if st.tool == 8 && st.effect == 1 {
            let sr = slider_rect(&layout, true);
            p.text(fonts_ref, "模糊度", b.x + 10.0, sr.y + 6.0, 11.5, pal.muted);
            draw_sharp_slider(
                &mut p,
                sr,
                st.strength as f32,
                st.blur_strength_range.min as f32,
                st.blur_strength_range.max as f32,
                &pal,
            );
            let sn = number_rect(&layout, true);
            p.rect(sn, pal.bg_alt);
            p.border(sn, if st.number_input_active == 2 { pal.accent } else { pal.border }, 1.0);
            let s_str = if st.number_input_active == 2 {
                unsafe { st.number_input_text.as_str() }.to_owned()
            } else {
                st.strength.to_string()
            };
            let sw = measure_w(fonts_ref, &s_str, 11.5, sn.width);
            p.text(fonts_ref, &s_str, sn.x + (sn.width - sw) * 0.5, sn.y + 6.0, 11.5, pal.ink);
        }
    }
    true
}

extern "C" fn s_draw_menu(
    canvas: *mut HudCanvasC,
    logical: HudSizeU,
    sel: HudRectF,
    st: *const HudStateC,
    fonts: *const HudFontApiC,
    _bg: *const HudBackdropC,
) -> bool {
    let Some(st) = (unsafe { st.as_ref() }) else {
        return false;
    };
    if st.menu == HUD_MENU_NONE {
        return true;
    }
    let Some(mut p) = (unsafe { painter_from(canvas) }) else {
        return false;
    };
    let fonts_ref = unsafe { fonts.as_ref() };
    let pal = Palette::for_mode(st.dark);
    let m = menu_box_impl(st, (logical.width, logical.height), sel, st.menu);
    p.panel(m, &pal);
    let pointer = (st.pointer.x, st.pointer.y);

    if st.menu == HUD_MENU_COLORS {
        for custom in [false, true] {
            let r = picker_control(m, HUD_PICK_TAB, u32::from(custom));
            let active = st.picker_custom == custom;
            p.rect(r, if active { pal.accent_bg } else { pal.bg_alt });
            p.border(r, if active { pal.accent } else { pal.border }, 1.0);
            let label = if custom { "自定义" } else { "色板" };
            let lw = measure_w(fonts_ref, label, 12.0, r.width);
            p.text(fonts_ref, label, r.x + (r.width - lw) * 0.5, r.y + 7.0, 12.0, if active { pal.accent } else { pal.ink });
        }
        let eye = picker_control(m, HUD_PICK_SAMPLE, 0);
        p.rect(eye, if eye.contains(pointer) { pal.hover } else { pal.bg_alt });
        p.border(eye, pal.border, 1.0);
        p.icon("pipette", centered(eye, 18.0), pal.ink);
        let current = st.color.to_array();
        if st.picker_custom {
            let hsv = st.picker_hsv.to_array();
            let sv = picker_control(m, HUD_PICK_ADJUST, u32::from(HUD_TRACK_SV));
            p.ramp(sv, false, &[WHITE, from_hsv([hsv[0], 1.0, 1.0], 255)]);
            p.ramp(sv, true, &[[0; 4], rgb(0)]);
            p.border(sv, pal.border, 1.0);
            let hue = picker_control(m, HUD_PICK_ADJUST, u32::from(HUD_TRACK_HUE));
            let hues = [0., 60., 120., 180., 240., 300., 360.].map(|h| from_hsv([h, 1.0, 1.0], 255));
            p.ramp(hue, false, &hues);
            p.border(hue, pal.border, 1.0);
        } else {
            for (i, &c) in SWATCHES.iter().enumerate() {
                let r = picker_control(m, HUD_PICK_SWATCH, i as u32);
                p.rect(r, c);
                p.border(r, if current[..3] == c[..3] { pal.accent } else { pal.border }, if current[..3] == c[..3] { 2.0 } else { 1.0 });
            }
        }
        p.text(fonts_ref, "最近", m.x + 12.0, m.y + 191.0, 11.5, pal.muted);
        let recent = if st.picker_recent_len == 0 || st.picker_recent_ptr.is_null() {
            &[][..]
        } else {
            unsafe { core::slice::from_raw_parts(st.picker_recent_ptr, st.picker_recent_len) }
        };
        for i in 0..7 {
            let r = picker_control(m, HUD_PICK_RECENT, i as u32);
            if let Some(&c) = recent.get(i) {
                p.rect(r, c.to_array());
            } else {
                p.rect(r, pal.bg_alt);
            }
            p.border(r, pal.border, 1.0);
        }
        let hex_r = picker_control(m, HUD_PICK_INPUT, u32::from(HUD_FIELD_HEX));
        p.rect(hex_r, pal.bg_alt);
        p.border(hex_r, if st.picker_input_field == HUD_FIELD_HEX { pal.accent } else { pal.border }, 1.0);
        let hex_val = format!("#{}", if st.picker_input_field == HUD_FIELD_HEX {
            unsafe { st.picker_input_text.as_str() }.to_owned()
        } else {
            hex(current)
        });
        p.text(fonts_ref, &hex_val, hex_r.x + 8.0, hex_r.y + 7.0, 12.0, pal.ink);
        let copy_r = picker_control(m, HUD_PICK_COPY, 0);
        p.rect(copy_r, if copy_r.contains(pointer) { pal.hover } else { pal.bg_alt });
        p.border(copy_r, pal.border, 1.0);
        p.icon("copy", centered(copy_r, 16.0), pal.ink);

        let alpha_r = picker_control(m, HUD_PICK_ADJUST, u32::from(HUD_TRACK_ALPHA));
        p.ramp(alpha_r, false, &[[current[0], current[1], current[2], 0], [current[0], current[1], current[2], 255]]);
        p.border(alpha_r, pal.border, 1.0);

        let op_r = picker_control(m, HUD_PICK_INPUT, u32::from(HUD_FIELD_OPACITY));
        p.rect(op_r, pal.bg_alt);
        p.border(op_r, if st.picker_input_field == HUD_FIELD_OPACITY { pal.accent } else { pal.border }, 1.0);
        let op_str = format!("{}%", if st.picker_input_field == HUD_FIELD_OPACITY {
            unsafe { st.picker_input_text.as_str() }.to_owned()
        } else {
            opacity(current[3]).to_string()
        });
        p.text(fonts_ref, &op_str, op_r.x + 8.0, op_r.y + 7.0, 12.0, pal.ink);
    } else {
        let items: &[(&str, &str, bool)] = if st.menu == HUD_MENU_SHAPES {
            &[
                ("矩形", "shape-rectangle", st.shape == 2),
                ("圆形", "shape-circle", st.shape == 14),
                ("方形", "shape-square", st.shape == 13),
                ("直线", "shape-line", st.shape == 4),
                ("箭头", "shape-arrow", st.shape == 5),
            ]
        } else {
            &[
                ("马赛克", "effects", st.effect == 0),
                ("高斯模糊", "blur", st.effect == 1),
            ]
        };
        for (i, (label, icon, selected)) in items.iter().enumerate() {
            let r = menu_item_box(m, i);
            if r.contains(pointer) {
                p.rect(r, pal.hover);
            } else if *selected {
                p.rect(r, pal.accent_bg);
                p.rect(HudRectF { x: r.x, y: r.y, width: 3.0, height: r.height }, pal.accent);
            }
            p.icon(icon, HudRectF { x: r.x + 8.0, y: r.y + 6.0, width: 18.0, height: 18.0 }, if *selected { pal.accent } else { pal.ink });
            p.text(fonts_ref, label, r.x + 34.0, r.y + 7.5, 12.0, if *selected { pal.accent } else { pal.ink });
        }
    }
    true
}

static SHARP_HUD_V1: BabryHudV1 = BabryHudV1 {
    abi_version: BABRY_HUD_ABI_VERSION,
    id: HudStrC::from_str("sharp"),
    name: HudStrC::from_str("直角极简"),
    shadow_margin: s_shadow_margin,
    needs_backdrop: s_needs_backdrop,
    selection_border: s_selection_border,
    handle_boxes: s_handle_boxes,
    toolbar_bounds: s_toolbar_bounds,
    menu_bounds: s_menu_bounds,
    hit_test: s_hit_test,
    slider_value: s_slider_value,
    adjust_color: s_adjust_color,
    tooltip_query: s_tooltip_query,
    label_box: s_label_box,
    selection_label_box: s_selection_label_box,
    banner_box: s_banner_box,
    error_box: s_error_box,
    context_menu_size: s_context_menu_size,
    context_item_box: s_context_item_box,
    context_hit: s_context_hit,
    draw_panel: s_draw_panel,
    draw_handle: s_draw_handle,
    draw_label: s_draw_label,
    draw_notice: s_draw_notice,
    draw_tooltip: s_draw_tooltip,
    draw_context_menu: s_draw_context_menu,
    draw_toolbar: s_draw_toolbar,
    draw_menu: s_draw_menu,
};

#[unsafe(no_mangle)]
pub extern "C" fn babry_hud_v1() -> *const BabryHudV1 {
    &SHARP_HUD_V1
}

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
extern "C" fn atan2f(y: f32, x: f32) -> f32 {
    f64::from(y).atan2(f64::from(x)) as f32
}

#[cfg(test)]
mod tests {
    use babry::{
        font::Fonts,
        hud::LoadedHud,
        native_ui::{BoxF, EditorUi},
        theme,
    };
    use std::path::PathBuf;
    use tiny_skia::Transform;

    #[test]
    fn sharp_theme_hud_and_console_switch_cleanly_from_default() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../target/release/themes");
        unsafe { std::env::set_var("BABRY_THEME_DIR", &dir) };

        let themes = theme::list_themes();
        assert!(themes.iter().any(|t| t.id == "default" && t.console_bin.is_some()));
        assert!(themes.iter().any(|t| t.id == "sharp" && t.console_bin.is_some()));

        let sharp_console = theme::resolve_console_exe("sharp").unwrap();
        let default_console = theme::resolve_console_exe("default").unwrap();
        assert_ne!(
            std::fs::canonicalize(&sharp_console).unwrap(),
            std::fs::canonicalize(&default_console).unwrap()
        );

        let default_hud = LoadedHud::load("default");
        let sharp_hud = LoadedHud::load("sharp");
        assert_eq!(default_hud.id(), "default");
        assert_eq!(sharp_hud.id(), "sharp");
        assert_eq!(default_hud.shadow_margin(), 12.0);
        assert_eq!(sharp_hud.shadow_margin(), 0.0);
        assert!(default_hud.needs_backdrop());
        assert!(!sharp_hud.needs_backdrop());
        assert_ne!(
            default_hud.selection_border(false),
            sharp_hud.selection_border(false)
        );

        let mut ui = EditorUi {
            editing: true,
            dark: false,
            hud: sharp_hud.clone(),
            ..Default::default()
        };
        ui.toolbar_position = Some((20.0, 20.0));
        let mut sharp_px = vec![0u8; 800 * 120 * 4];
        let mut fonts = Fonts::new();
        sharp_hud
            .draw_toolbar(
                &mut sharp_px,
                (800, 120),
                Transform::identity(),
                (800, 120),
                BoxF {
                    x: 10.0,
                    y: 10.0,
                    width: 400.0,
                    height: 80.0,
                },
                &ui,
                &mut fonts,
                None,
            )
            .unwrap();
        // 顶边 2px 应为亮色主题青绿强调色 [0, 150, 110, 255]。
        let top_accent = &sharp_px[(20 * 800 + 40) * 4..((20 * 800 + 40) * 4 + 4)];
        assert_eq!(top_accent, &[0, 150, 110, 255]);
    }
}

