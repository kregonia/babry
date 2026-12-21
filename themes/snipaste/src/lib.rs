//! Snipaste 经典风格官方备选 HUD 主题（`BabryHudV1`）。
//!
//! 设计特点：
//! - 全程 0px 锐利直角（工具栏、参数子栏、下拉菜单、选色器、角点手柄、标签、右键菜单、横幅）
//! - 经典蓝灰配色：浅色纯白/冷灰 `#F8F9FA` + 天蓝 `#2080F0`；深色板岩灰 `#25272B` + 亮蓝 `#3B9EFF`
//! - 极轻 2px 立体投影（`shadow_margin = 3.0`）+ 1px 清晰钢灰边框，无背景模糊开销（`needs_backdrop = false`）
//! - 经典 Snipaste 白底蓝框方形选区手柄 + 深色高对比度尺寸标 + 贴靠式参数栏
use babry_hud_protocol::{
    BABRY_HUD_ABI_VERSION, BabryHudV1, HUD_ACTION_BLANK, HUD_ACTION_CANCEL, HUD_ACTION_COLOR,
    HUD_ACTION_COPY, HUD_ACTION_DISMISS, HUD_ACTION_EFFECT, HUD_ACTION_GRIP, HUD_ACTION_LONGSHOT,
    HUD_ACTION_NUMBER, HUD_ACTION_OCR, HUD_ACTION_OPEN, HUD_ACTION_PICKER,
    HUD_ACTION_PIN, HUD_ACTION_PRESET, HUD_ACTION_REDO, HUD_ACTION_SAVE, HUD_ACTION_SHAPE,
    HUD_ACTION_STRENGTH, HUD_ACTION_STRENGTH_NUMBER, HUD_ACTION_TOOL, HUD_ACTION_UNDO,
    HUD_ACTION_WIDTH, HUD_EFFECT_KEEP_MENU, HUD_EFFECT_SHAPE_BRUSH, HUD_EFFECT_SHAPE_CIRCLE,
    HUD_EFFECT_SHAPE_ELLIPSE, HUD_EFFECT_SHAPE_RECT, HUD_EFFECT_SHAPE_SQUARE, HUD_FIELD_HEX,
    HUD_FIELD_OPACITY, HUD_MENU_COLORS, HUD_MENU_EFFECTS, HUD_MENU_NONE, HUD_MENU_SHAPES,
    HUD_NOTICE_ERROR, HUD_NOTICE_SUCCESS, HUD_PICK_ADJUST, HUD_PICK_BACKGROUND, HUD_PICK_COPY,
    HUD_PICK_INPUT, HUD_PICK_RECENT, HUD_PICK_SAMPLE, HUD_PICK_SWATCH, HUD_PICK_TAB,
    HUD_TRACK_ALPHA, HUD_TRACK_HUE, HUD_TRACK_SV, HUD_VERB_CLOSE, HUD_VERB_CUBIC_TO,
    HUD_VERB_LINE_TO, HUD_VERB_MOVE_TO, HUD_VERB_QUAD_TO, HudActionC, HudBackdropC, HudCanvasC,
    HudFontApiC, HudHsv, HudPathVerbC, HudPointD, HudPointF, HudRectF, HudRgba, HudSizeF, HudSizeU,
    HudStateC, HudStrC, HudToolRangeC, hud_effect_is_blur, hud_effect_pack, hud_effect_shape,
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
    [255, 204, 0, 255],
    [32, 128, 240, 255],
    [46, 178, 88, 255],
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
    rgb(0x2080f0),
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
    sub_bg: ColorValue,
    input_bg: ColorValue,
    border: ColorValue,
    divider: ColorValue,
    accent: ColorValue,
    accent_hover: ColorValue,
    accent_tint: ColorValue,
    ink: ColorValue,
    muted: ColorValue,
    hover: ColorValue,
    danger: ColorValue,
    danger_bg: ColorValue,
    success: ColorValue,
    badge_bg: ColorValue,
    badge_ink: ColorValue,
    shadow: ColorValue,
}

impl Palette {
    fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                bg: [37, 39, 43, 255],
                sub_bg: [30, 32, 36, 255],
                input_bg: [24, 26, 30, 255],
                border: [66, 71, 80, 255],
                divider: [58, 62, 70, 255],
                accent: [59, 158, 255, 255],
                accent_hover: [40, 128, 218, 255],
                accent_tint: [59, 158, 255, 48],
                ink: [236, 239, 244, 255],
                muted: [154, 160, 171, 255],
                hover: [52, 56, 64, 255],
                danger: [240, 82, 82, 255],
                danger_bg: [224, 64, 64, 235],
                success: [52, 199, 110, 255],
                badge_bg: [22, 24, 28, 236],
                badge_ink: [245, 247, 250, 255],
                shadow: [0, 0, 0, 88],
            }
        } else {
            Self {
                bg: [248, 249, 250, 255],
                sub_bg: [241, 243, 246, 255],
                input_bg: WHITE,
                border: [196, 202, 210, 255],
                divider: [216, 220, 226, 255],
                accent: [32, 128, 240, 255],
                accent_hover: [24, 112, 216, 255],
                accent_tint: [32, 128, 240, 34],
                ink: [40, 44, 52, 255],
                muted: [107, 114, 128, 255],
                hover: [228, 236, 247, 255],
                danger: [214, 52, 52, 255],
                danger_bg: [214, 52, 52, 240],
                success: [36, 158, 86, 255],
                badge_bg: [31, 34, 39, 232],
                badge_ink: [248, 250, 252, 255],
                shadow: [15, 23, 42, 42],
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

fn is_effect_brush(st: &HudStateC) -> bool {
    st.tool == 8 && hud_effect_shape(st.effect) == HUD_EFFECT_SHAPE_BRUSH
}

fn is_effect_shape_mode(st: &HudStateC) -> bool {
    st.tool == 8 && hud_effect_shape(st.effect) != HUD_EFFECT_SHAPE_BRUSH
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
        (8, e) if hud_effect_is_blur(e) => Some(9),
        (9, _) => Some(9),
        (8, _) => Some(8),
        (12, _) => Some(10),
        (7, _) => Some(11),
        _ => None,
    }
}

fn value_range(state: &HudStateC) -> HudToolRangeC {
    if is_effect_shape_mode(state) {
        return state.blur_strength_range;
    }
    active_slot(state.tool, state.effect).map_or(state.tool_ranges[0], |i| state.tool_ranges[i])
}

fn current_value(state: &HudStateC) -> u32 {
    if is_effect_shape_mode(state) {
        return state.strength;
    }
    active_slot(state.tool, state.effect)
        .map_or(state.tool_ranges[0].default_val, |i| state.tool_values[i])
}

fn presets(st: &HudStateC) -> [u32; 4] {
    if is_effect_shape_mode(st) {
        if hud_effect_is_blur(st.effect) {
            [4, 8, 12, 18]
        } else {
            [6, 10, 16, 24]
        }
    } else if matches!(st.tool, 10 | 11) {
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

const SCREEN_MARGIN: f32 = 4.0;
const TOOL_ROW_HEIGHT: f32 = 36.0;
const PARAM_ROW_HEIGHT: f32 = 34.0;
const STRENGTH_ROW_HEIGHT: f32 = 32.0;
const COMPACT_SLIDER_X: f32 = 42.0;
const SLIDER_WIDTH: f32 = 120.0;
const NUMBER_GAP: f32 = 8.0;
const NUMBER_WIDTH: f32 = 42.0;

// 紧凑布局中，颜色组跟在数值框后面，保留原有的组间距。
const COLOR_GROUP_GAP: f32 = 40.0;
const COMPACT_COLOR_X: f32 =
    COMPACT_SLIDER_X + SLIDER_WIDTH + NUMBER_GAP + NUMBER_WIDTH + COLOR_GROUP_GAP;
const TOP_COLOR_STEP: f32 = 26.0;
const COMPACT_COLOR_STEP: f32 = 25.0;
const COLOR_COUNT: usize = QUICK_COLORS.len() + 1;
const COMPACT_COLORS_WIDTH: f32 = COMPACT_COLOR_STEP * COLOR_COUNT as f32;
const COLOR_HEIGHT: f32 = 28.0;

struct Layout {
    bounds: HudRectF,
    grip: HudRectF,
    buttons: Vec<Slot>,
    dividers: Vec<f32>,
    shapes_anchor: f32,
    effects_anchor: f32,
    top_colors: bool,
    colors_below: bool,
    main_height: f32,
}

impl Layout {
    fn params_y(&self) -> f32 {
        self.bounds.y + self.main_height
    }

    fn color_box(&self, idx: usize) -> HudRectF {
        let inset = (PARAM_ROW_HEIGHT - COLOR_HEIGHT) * 0.5;
        let (x, y, step) = if self.top_colors {
            (
                self.dividers[0] + 5.0,
                self.bounds.y + (TOOL_ROW_HEIGHT - COLOR_HEIGHT) * 0.5,
                TOP_COLOR_STEP,
            )
        } else if self.colors_below {
            // 从底部定位，给马赛克和模糊画笔的第二行强度控件留出空间。
            let row_y = self.bounds.y + self.bounds.height - PARAM_ROW_HEIGHT;
            (
                self.bounds.x + (self.bounds.width - COMPACT_COLORS_WIDTH) * 0.5,
                row_y + inset,
                COMPACT_COLOR_STEP,
            )
        } else {
            // 与参数同排时保留顶部分隔线下方的 1 px 偏移。
            (
                self.bounds.x + COMPACT_COLOR_X,
                self.params_y() + inset + 1.0,
                COMPACT_COLOR_STEP,
            )
        };
        HudRectF {
            x: x + idx as f32 * step,
            y,
            width: step,
            height: COLOR_HEIGHT,
        }
    }

    fn preset_box(&self, i: usize) -> HudRectF {
        let slider = slider_rect(self, false);
        HudRectF {
            x: self.bounds.x + 10.0 + 25.0 * i as f32,
            y: slider.y,
            width: 23.0,
            height: slider.height,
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
        Some((action_simple(HUD_ACTION_CANCEL), "cancle", None)),
        Some((action_simple(HUD_ACTION_COPY), "copy", None)),
    ]);

    let pad_x = 5.0_f32;
    let grip_w = 16.0_f32;
    let btn = 28.0_f32;
    let chev = 11.0_f32;
    let gap = 2.0_f32;
    let div_w = 9.0_f32;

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

    let max_w = (screen.0 as f32 - 2.0 * SCREEN_MARGIN).max(1.0);
    let palette_w = TOP_COLOR_STEP * COLOR_COUNT as f32 + div_w + 2.0;
    let top_colors = content_w + palette_w <= max_w;
    let width = (content_w + if top_colors { palette_w } else { 0.0 })
        .max(440.0)
        .min(max_w);
    let wrapped = content_w > max_w;
    // 按整组点击区域（含调色板）判断能否放入参数行，定位工具栏前计入换行高度。
    let colors_below =
        state.tool != 0 && !top_colors && width < COMPACT_COLOR_X + COMPACT_COLORS_WIDTH;
    let main_height = TOOL_ROW_HEIGHT * if wrapped { 2.0 } else { 1.0 };
    let mut height = main_height;
    if state.tool != 0 {
        height += PARAM_ROW_HEIGHT;
        if is_effect_brush(state) {
            height += STRENGTH_ROW_HEIGHT;
        }
        if colors_below {
            height += PARAM_ROW_HEIGHT;
        }
    }

    let (raw_x, raw_y) = if state.has_toolbar_position {
        (state.toolbar_position.x, state.toolbar_position.y)
    } else {
        // Snipaste 风格：默认紧贴选区右下角外侧。
        let below = sel.y + sel.height + 6.0;
        let above = sel.y - height - 6.0;
        let y = if below + height + SCREEN_MARGIN <= screen.1 as f32 {
            below
        } else if above >= SCREEN_MARGIN {
            above
        } else {
            sel.y + sel.height - height - 6.0
        };
        (sel.x + sel.width - width, y)
    };
    let max_x = (screen.0 as f32 - width - SCREEN_MARGIN).max(SCREEN_MARGIN);
    let max_y = (screen.1 as f32 - height - SCREEN_MARGIN).max(SCREEN_MARGIN);
    let bounds = HudRectF {
        x: snap(raw_x.clamp(SCREEN_MARGIN, max_x), state.grid),
        y: snap(raw_y.clamp(SCREEN_MARGIN, max_y), state.grid),
        width,
        height,
    };

    let grip = HudRectF {
        x: bounds.x + pad_x,
        y: bounds.y + (TOOL_ROW_HEIGHT - btn) * 0.5,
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
                row_y += TOOL_ROW_HEIGHT;
            }
            None => {
                dividers.push(cursor + div_w * 0.5);
                cursor += div_w;
                if top_colors && dividers.len() == 1 {
                    cursor += palette_w - div_w;
                    dividers.push(cursor + div_w * 0.5);
                    cursor += div_w;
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
        colors_below,
        main_height,
    }
}

fn slider_rect(layout: &Layout, strength: bool) -> HudRectF {
    let b = layout.bounds;
    let height = 24.0;
    let (x, y, width) = if strength {
        let x = 56.0;
        let available = b.width - x - NUMBER_GAP - NUMBER_WIDTH - 12.0;
        let bottom = layout.params_y() + PARAM_ROW_HEIGHT + STRENGTH_ROW_HEIGHT;
        (x, bottom - height - 5.0, available.max(40.0))
    } else {
        let x = if layout.top_colors {
            118.0
        } else {
            COMPACT_SLIDER_X
        };
        let y = layout.params_y() + (PARAM_ROW_HEIGHT - height) * 0.5;
        (x, y, SLIDER_WIDTH)
    };
    HudRectF {
        x: b.x + x,
        y,
        width,
        height,
    }
}

fn number_rect(layout: &Layout, strength: bool) -> HudRectF {
    let s = slider_rect(layout, strength);
    HudRectF {
        x: s.x + s.width + NUMBER_GAP,
        y: s.y,
        width: NUMBER_WIDTH,
        height: s.height,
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
            for (i, n) in presets(state).into_iter().enumerate() {
                if (range.min..=range.max).contains(&n) {
                    out.push((layout.preset_box(i), action_u32(HUD_ACTION_PRESET, n)));
                }
            }
        }
        let shape_mode = is_effect_shape_mode(state);
        out.push((
            slider_rect(layout, false),
            action_simple(if shape_mode {
                HUD_ACTION_STRENGTH
            } else {
                HUD_ACTION_WIDTH
            }),
        ));
        out.push((
            number_rect(layout, false),
            action_simple(if shape_mode {
                HUD_ACTION_STRENGTH_NUMBER
            } else {
                HUD_ACTION_NUMBER
            }),
        ));
        if is_effect_brush(state) {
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
        x: b.x + 1.0,
        y: b.y + 3.0 + i as f32 * 28.0,
        width: b.width - 2.0,
        height: 28.0,
    }
}

fn picker_control(b: HudRectF, sub: u8, arg: u32) -> HudRectF {
    match (sub, arg) {
        (HUD_PICK_TAB, custom) => {
            rect_rel(b, if custom != 0 { 132.0 } else { 10.0 }, 10.0, 122.0, 26.0)
        }
        (HUD_PICK_SAMPLE, _) => rect_rel(b, 262.0, 10.0, 26.0, 26.0),
        (HUD_PICK_SWATCH, i) => rect_rel(
            b,
            10.0 + 35.0 * (i % 8) as f32,
            46.0 + 31.0 * (i / 8) as f32,
            32.0,
            27.0,
        ),
        (HUD_PICK_RECENT, i) => rect_rel(b, 66.0 + 32.0 * i as f32, 178.0, 28.0, 22.0),
        (HUD_PICK_ADJUST, 0) => rect_rel(b, 10.0, 46.0, 278.0, 98.0),
        (HUD_PICK_ADJUST, 1) => rect_rel(b, 10.0, 151.0, 278.0, 18.0),
        (HUD_PICK_INPUT, 1) => rect_rel(b, 10.0, 212.0, 92.0, 26.0),
        (HUD_PICK_COPY, _) => rect_rel(b, 102.0, 212.0, 26.0, 26.0),
        (HUD_PICK_ADJUST, 2) => rect_rel(b, 138.0, 212.0, 90.0, 26.0),
        (HUD_PICK_INPUT, 2) => rect_rel(b, 236.0, 212.0, 52.0, 26.0),
        _ => b,
    }
}

fn effect_tab_box(b: HudRectF, blur: bool) -> HudRectF {
    let w = (b.width - 8.0 - 2.0) * 0.5;
    HudRectF {
        x: b.x + 4.0 + if blur { w + 2.0 } else { 0.0 },
        y: b.y + 4.0,
        width: w,
        height: 26.0,
    }
}

fn effect_shape_box(b: HudRectF, i: usize) -> HudRectF {
    HudRectF {
        x: b.x + 1.0,
        y: b.y + 40.0 + i as f32 * 28.0,
        width: b.width - 2.0,
        height: 28.0,
    }
}

fn menu_box_impl(state: &HudStateC, screen: (u32, u32), sel: HudRectF, menu: u8) -> HudRectF {
    const GAP: f32 = 2.0;
    let layout = compute_layout(state, screen, sel);
    let bar = layout.bounds;
    let (ax, w, h) = match menu {
        HUD_MENU_SHAPES => (layout.shapes_anchor, 138.0, 146.0),
        HUD_MENU_EFFECTS => (layout.effects_anchor, 158.0, 186.0),
        HUD_MENU_COLORS => {
            let anchor = layout.color_box(QUICK_COLORS.len());
            let width = 298.0;
            (anchor.x + (anchor.width - width) * 0.5, width, 248.0)
        }
        _ => return HudRectF::default(),
    };
    let above = bar.y - h - GAP;
    let below = bar.y + bar.height + GAP;
    let max_y = (screen.1 as f32 - h - SCREEN_MARGIN).max(SCREEN_MARGIN);
    let y = if above >= SCREEN_MARGIN {
        snap(above, state.grid)
    } else if menu != HUD_MENU_COLORS || below <= max_y {
        snap(below.min(max_y), state.grid)
    } else {
        // 上下都放不下时，优先保留再次点击调色板按钮的空间，再尽量少遮挡工具栏。
        // 两个候选位置的横向范围相同，只需比较对齐网格后的纵向重叠。
        let anchor = layout.color_box(QUICK_COLORS.len());
        let overlap = |y: f32, r: HudRectF| ((y + h).min(r.y + r.height) - y.max(r.y)).max(0.0);
        let score = |y| (overlap(y, anchor), overlap(y, bar));
        let top = snap(SCREEN_MARGIN, state.grid);
        let bottom = snap(max_y, state.grid);
        if score(top) <= score(bottom) {
            top
        } else {
            bottom
        }
    };
    let max_x = (screen.0 as f32 - w - SCREEN_MARGIN).max(SCREEN_MARGIN);
    HudRectF {
        x: snap(ax.clamp(SCREEN_MARGIN, max_x), state.grid),
        y,
        width: w,
        height: h,
    }
}

fn hit_impl(
    state: &HudStateC,
    screen: (u32, u32),
    sel: HudRectF,
    p: (f64, f64),
) -> Option<HudActionC> {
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
                    (0..if state.picker_custom {
                        0
                    } else {
                        SWATCHES.len() as u32
                    })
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
        } else if state.menu == HUD_MENU_EFFECTS {
            let shape = hud_effect_shape(state.effect);
            let is_blur = hud_effect_is_blur(state.effect);
            for blur in [false, true] {
                if effect_tab_box(m, blur).contains(p) {
                    let packed = hud_effect_pack(blur, shape) | HUD_EFFECT_KEEP_MENU;
                    return Some(action_u32(HUD_ACTION_EFFECT, u32::from(packed)));
                }
            }
            for (i, s) in [
                HUD_EFFECT_SHAPE_BRUSH,
                HUD_EFFECT_SHAPE_RECT,
                HUD_EFFECT_SHAPE_SQUARE,
                HUD_EFFECT_SHAPE_CIRCLE,
                HUD_EFFECT_SHAPE_ELLIPSE,
            ]
            .into_iter()
            .enumerate()
            {
                if effect_shape_box(m, i).contains(p) {
                    let packed = hud_effect_pack(is_blur, s);
                    return Some(action_u32(HUD_ACTION_EFFECT, u32::from(packed)));
                }
            }
            return Some(action_simple(HUD_ACTION_BLANK));
        } else {
            let items: &[HudActionC] = &[
                action_u32(HUD_ACTION_SHAPE, 2),
                action_u32(HUD_ACTION_SHAPE, 14),
                action_u32(HUD_ACTION_SHAPE, 13),
                action_u32(HUD_ACTION_SHAPE, 4),
                action_u32(HUD_ACTION_SHAPE, 5),
            ];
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
// 0px 锐利矢量绘制器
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

struct GlyphCtx<'a> {
    emit: &'a mut dyn FnMut(Path),
}

// 普通文字可直接绘制每个字形，居中的提示要先收齐整行路径。两者共用相同的解析逻辑。
fn for_each_glyph(
    fonts: Option<&HudFontApiC>,
    s: &str,
    x: f32,
    y: f32,
    size: f32,
    mut emit: impl FnMut(Path),
) {
    let Some(api) = fonts else { return };
    if s.is_empty() {
        return;
    }
    let mut ctx = GlyphCtx { emit: &mut emit };
    (api.outline)(
        api.ctx,
        HudStrC::from_str(s),
        x,
        y,
        size,
        f32::INFINITY,
        glyph_sink,
        core::ptr::from_mut(&mut ctx).cast(),
    );
}

extern "C" fn glyph_sink(user_data: *mut c_void, verbs: *const HudPathVerbC, len: usize) {
    if user_data.is_null() || verbs.is_null() || len == 0 {
        return;
    }
    // outline 同步调用此函数，栈上的 GlyphCtx 在回调期间有效。
    // 宿主会为下一个字形复用 verbs 缓冲区，因此要在返回前构造独立的 Path。
    let ctx = unsafe { &mut *user_data.cast::<GlyphCtx<'_>>() };
    let list = unsafe { core::slice::from_raw_parts(verbs, len) };
    let mut b = PathBuilder::new();
    for v in list {
        let p = v.points;
        match v.verb {
            HUD_VERB_MOVE_TO => b.move_to(p[0], p[1]),
            HUD_VERB_LINE_TO => b.line_to(p[0], p[1]),
            HUD_VERB_QUAD_TO => b.quad_to(p[0], p[1], p[2], p[3]),
            HUD_VERB_CUBIC_TO => b.cubic_to(p[0], p[1], p[2], p[3], p[4], p[5]),
            HUD_VERB_CLOSE => b.close(),
            _ => {}
        }
    }
    if let Some(path) = b.finish() {
        (ctx.emit)(path);
    }
}

impl Painter<'_> {
    fn rect(&mut self, b: HudRectF, c: ColorValue) {
        if c[3] == 0 || b.width <= 0.0 || b.height <= 0.0 {
            return;
        }
        if let Some(r) = Rect::from_xywh(b.x, b.y, b.width, b.height) {
            self.pm.fill_rect(r, &paint(c), self.transform, None);
        }
    }

    fn border(&mut self, b: HudRectF, c: ColorValue, w: f32) {
        if w <= 0.0 || c[3] == 0 || b.width <= w || b.height <= w {
            return;
        }
        let h = w * 0.5;
        let Some(r) = Rect::from_xywh(b.x + h, b.y + h, b.width - w, b.height - w) else {
            return;
        };
        let mut pb = PathBuilder::new();
        pb.push_rect(r);
        let Some(path) = pb.finish() else { return };
        let stroke = Stroke {
            width: w,
            line_cap: LineCap::Square,
            line_join: LineJoin::Miter,
            ..Default::default()
        };
        self.pm
            .stroke_path(&path, &paint(c), &stroke, self.transform, None);
    }

    fn panel(&mut self, b: HudRectF, pal: &Palette) {
        // 极轻 2px 锐利直角阴影（无圆角），保持层次清晰。
        self.rect(
            HudRectF {
                x: b.x + 1.0,
                y: b.y + 2.0,
                width: b.width,
                height: b.height,
            },
            pal.shadow,
        );
        self.rect(b, pal.bg);
        self.border(b, pal.border, 1.0);
    }

    fn checker(&mut self, b: HudRectF, cell: f32) {
        let mut y = b.y;
        let mut row = 0usize;
        while y < b.y + b.height {
            let h = cell.min(b.y + b.height - y);
            let mut x = b.x;
            let mut col = row % 2;
            while x < b.x + b.width {
                let w = cell.min(b.x + b.width - x);
                let tone = if col.is_multiple_of(2) {
                    [232, 234, 238, 255]
                } else {
                    [196, 200, 208, 255]
                };
                self.rect(HudRectF { x, y, width: w, height: h }, tone);
                x += cell;
                col += 1;
            }
            y += cell;
            row += 1;
        }
    }

    fn ramp(&mut self, b: HudRectF, vertical: bool, stops: &[ColorValue]) {
        if stops.len() < 2 || b.width <= 0.0 || b.height <= 0.0 {
            return;
        }
        let end = if vertical {
            Point::from_xy(b.x, b.y + b.height)
        } else {
            Point::from_xy(b.x + b.width, b.y)
        };
        let gs: Vec<_> = stops
            .iter()
            .enumerate()
            .map(|(i, c)| {
                GradientStop::new(
                    i as f32 / (stops.len() - 1) as f32,
                    Color::from_rgba8(c[0], c[1], c[2], c[3]),
                )
            })
            .collect();
        let Some(shader) =
            LinearGradient::new(Point::from_xy(b.x, b.y), end, gs, SpreadMode::Pad, Transform::identity())
        else {
            return;
        };
        let p = Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        if let Some(r) = Rect::from_xywh(b.x, b.y, b.width, b.height) {
            self.pm.fill_rect(r, &p, self.transform, None);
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
        if c[3] == 0 {
            return;
        }
        let fill = paint(c);
        for_each_glyph(fonts, s, x, y, size, |path| {
            self.pm
                .fill_path(&path, &fill, FillRule::Winding, self.transform, None);
        });
    }

    fn text_centered_y(
        &mut self,
        fonts: Option<&HudFontApiC>,
        s: &str,
        x: f32,
        center_y: f32,
        size: f32,
        c: ColorValue,
    ) {
        if c[3] == 0 {
            return;
        }
        // 同一字号下，各字体的行内留白也有差异。按整行轮廓居中，保留中文与快捷键的相对位置。
        let mut glyphs = Vec::new();
        let (mut top, mut bottom) = (f32::INFINITY, f32::NEG_INFINITY);
        for_each_glyph(fonts, s, x, 0.0, size, |path| {
            // 贝塞尔控制点可能落在笔画之外，取曲线的实际极值来确定上下边界。
            if let Some(bounds) = path.compute_tight_bounds()
                && bounds.width() > 0.0
                && bounds.height() > 0.0
            {
                top = top.min(bounds.top());
                bottom = bottom.max(bounds.bottom());
                glyphs.push(path);
            }
        });
        if glyphs.is_empty() {
            return;
        }
        let dy = center_y - (top + bottom) * 0.5;
        // dy 的单位是逻辑像素，先平移再应用画布缩放。
        let transform = self.transform.pre_translate(0.0, dy);
        let fill = paint(c);
        for path in &glyphs {
            self.pm
                .fill_path(path, &fill, FillRule::Winding, transform, None);
        }
    }

    fn icon(&mut self, name: &str, b: HudRectF, c: ColorValue) {
        static CACHE: OnceLock<Vec<Icon>> = OnceLock::new();
        let list = CACHE.get_or_init(icons::definitions);
        let Some(icon) = list.iter().find(|i| i.name == name) else {
            return;
        };
        let scale = b.width.min(b.height) / 24.0;
        let t = self
            .transform
            .pre_translate(b.x, b.y)
            .pre_scale(scale, scale);
        let p = paint(c);
        for (path, width) in &icon.paths {
            let stroke = Stroke {
                width: *width,
                line_cap: LineCap::Square,
                line_join: LineJoin::Miter,
                ..Default::default()
            };
            self.pm.stroke_path(path, &p, &stroke, t, None);
        }
    }
}

unsafe fn painter_from<'a>(canvas: *mut HudCanvasC) -> Option<Painter<'a>> {
    let c = unsafe { canvas.as_mut() }?;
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
    3.0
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
    let r = slider_rect(&layout, strength && !is_effect_shape_mode(st));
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
        (HUD_ACTION_CANCEL, _, _) => "退出 (Esc)",
        (HUD_ACTION_GRIP, _, _) => "拖动工具栏",
        (HUD_ACTION_OPEN, HUD_MENU_COLORS, _) => "调色板",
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
    let w = (measure_w(unsafe { fonts.as_ref() }, unsafe { text.as_str() }, 11.5, 420.0) + 18.0)
        .max(82.0)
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
        height: 30.0,
    }
}

extern "C" fn s_error_box(scr: HudSizeU, grid: f32) -> HudRectF {
    let w = 480.0_f32.min((scr.width as f32 - 8.0).max(120.0));
    HudRectF {
        x: snap(((scr.width as f32 - w) * 0.5).max(4.0), grid),
        y: snap(14.0, grid),
        width: w,
        height: 30.0,
    }
}

extern "C" fn s_context_menu_size(items: usize) -> HudSizeF {
    HudSizeF {
        width: 148.0,
        height: 6.0 + items as f32 * 28.0,
    }
}

extern "C" fn s_context_item_box(index: usize) -> HudRectF {
    HudRectF {
        x: 1.0,
        y: 3.0 + index as f32 * 28.0,
        width: 146.0,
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
    bounds: HudRectF,
    _radius: f32,
    dark: bool,
    _bg: *const HudBackdropC,
) -> bool {
    let Some(mut p) = (unsafe { painter_from(canvas) }) else {
        return false;
    };
    p.panel(bounds, &Palette::for_mode(dark));
    true
}

extern "C" fn s_draw_handle(canvas: *mut HudCanvasC, b: HudRectF, dark: bool) -> bool {
    let Some(mut p) = (unsafe { painter_from(canvas) }) else {
        return false;
    };
    let pal = Palette::for_mode(dark);
    // 经典 Snipaste：白底蓝框 0px 方形角点控制柄。
    p.rect(b, WHITE);
    p.border(b, pal.accent, 1.5);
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
    let label = unsafe { text.as_str() };
    p.rect(b, pal.badge_bg);
    p.border(b, if snapped { pal.accent } else { [70, 76, 86, 220] }, 1.0);
    if snapped {
        p.rect(
            HudRectF {
                x: b.x,
                y: b.y,
                width: 2.5,
                height: b.height,
            },
            pal.accent,
        );
    }
    p.text(
        unsafe { fonts.as_ref() },
        label,
        b.x + 8.0,
        b.y + 5.5,
        11.5,
        pal.badge_ink,
    );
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
    let accent = match kind {
        HUD_NOTICE_ERROR => pal.danger,
        HUD_NOTICE_SUCCESS => pal.success,
        _ => pal.accent,
    };
    p.panel(b, &pal);
    p.rect(
        HudRectF {
            x: b.x,
            y: b.y,
            width: 3.0,
            height: b.height,
        },
        accent,
    );
    let text = unsafe { msg.as_str() };
    let fonts_ref = unsafe { fonts.as_ref() };
    let tw = measure_w(fonts_ref, text, 12.0, b.width - 24.0);
    p.text(
        fonts_ref,
        text,
        b.x + ((b.width - tw) * 0.5).max(12.0),
        b.y + 9.0,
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
    p.rect(b, pal.badge_bg);
    p.border(b, [72, 78, 88, 220], 1.0);
    p.text_centered_y(
        unsafe { fonts.as_ref() },
        unsafe { label.as_str() },
        b.x + 7.0,
        b.y + b.height * 0.5,
        11.5,
        pal.badge_ink,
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
    let pal = Palette::for_mode(dark);
    let size = s_context_menu_size(items_len);
    p.panel(
        HudRectF {
            x: origin.x,
            y: origin.y,
            width: size.width,
            height: size.height,
        },
        &pal,
    );
    let fonts_ref = unsafe { fonts.as_ref() };
    for i in 0..items_len {
        let local = s_context_item_box(i);
        let r = HudRectF {
            x: origin.x + local.x,
            y: origin.y + local.y,
            width: local.width,
            height: local.height,
        };
        let is_hover = i == hover;
        let is_danger = i == danger;
        if is_hover {
            p.rect(r, if is_danger { pal.danger_bg } else { pal.accent });
        }
        if !items_ptr.is_null() {
            let label = unsafe { (*items_ptr.add(i)).as_str() };
            let fg = if is_hover {
                WHITE
            } else if is_danger {
                pal.danger
            } else {
                pal.ink
            };
            p.text(fonts_ref, label, r.x + 12.0, r.y + 7.5, 12.0, fg);
        }
    }
    true
}

fn draw_square_swatch(
    p: &mut Painter<'_>,
    r: HudRectF,
    c: ColorValue,
    current: ColorValue,
    pal: &Palette,
) {
    let sq = centered(r, 16.0);
    p.rect(sq, c);
    p.border(sq, pal.border, 1.0);
    if current[..3] == c[..3] {
        p.border(sq.inset(-2.0), pal.accent, 1.5);
    }
}

fn draw_slider(p: &mut Painter<'_>, b: HudRectF, val: f32, min: f32, max: f32, pal: &Palette) {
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
        pal.divider,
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
    let kx = (b.x + b.width * frac - 4.0).clamp(b.x - 1.0, b.x + b.width - 7.0);
    let knob = HudRectF {
        x: kx,
        y: mid_y - 7.0,
        width: 8.0,
        height: 14.0,
    };
    p.rect(knob, pal.input_bg);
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

    // 贴靠式参数子栏使用微深底色区分，与 Snipaste 一致。
    if st.tool != 0 {
        let py = layout.params_y();
        p.rect(
            HudRectF {
                x: b.x + 1.0,
                y: py,
                width: b.width - 2.0,
                height: (b.y + b.height - py - 1.0).max(0.0),
            },
            pal.sub_bg,
        );
        p.rect(
            HudRectF {
                x: b.x + 1.0,
                y: py,
                width: b.width - 2.0,
                height: 1.0,
            },
            pal.divider,
        );
    }

    let hovered = hit_impl(st, screen, sel, (st.pointer.x, st.pointer.y));
    if hovered == Some(action_simple(HUD_ACTION_GRIP)) {
        p.rect(layout.grip, pal.hover);
    }
    p.icon("grip", centered(layout.grip, 14.0), pal.muted);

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
        let is_copy = slot.action.kind == HUD_ACTION_COPY;
        let is_cancel = slot.action.kind == HUD_ACTION_CANCEL;

        if selected {
            let bg = if slot.action.kind == HUD_ACTION_LONGSHOT && st.longshot {
                pal.danger_bg
            } else {
                pal.accent_tint
            };
            p.rect(full, bg);
            p.border(
                full,
                if slot.action.kind == HUD_ACTION_LONGSHOT && st.longshot {
                    pal.danger
                } else {
                    pal.accent
                },
                1.0,
            );
        } else if is_hover {
            if is_copy {
                p.rect(full, pal.accent_hover);
            } else if is_cancel {
                p.rect(full, pal.danger_bg);
            } else {
                p.rect(full, pal.hover);
            }
        }

        let icon_name = match (slot.action.kind, slot.action.u32_arg) {
            (HUD_ACTION_TOOL, 2) => match st.shape {
                14 => "shape-circle",
                13 => "shape-square",
                4 => "shape-line",
                5 => "shape-arrow",
                _ => slot.icon,
            },
            (HUD_ACTION_TOOL, 8) if hud_effect_is_blur(st.effect) => "blur",
            (HUD_ACTION_LONGSHOT, _) if st.longshot => "longshot-stop",
            (HUD_ACTION_LONGSHOT, _) if st.trim_state != 0 => "crop",
            (HUD_ACTION_COPY, _) => "check",
            _ => slot.icon,
        };
        let fg = if (is_copy || is_cancel) && is_hover {
            WHITE
        } else if is_copy {
            pal.success
        } else if is_cancel {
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
        p.icon(icon_name, centered(slot.rect, 18.0), fg);
        if let Some((cb, _)) = slot.chevron {
            p.icon(
                "chevron",
                centered(cb, 10.0),
                if selected { pal.accent } else { pal.muted },
            );
        }
    }

    for x in &layout.dividers {
        p.rect(
            HudRectF {
                x: *x,
                y: b.y + 8.0,
                width: 1.0,
                height: 20.0,
            },
            pal.divider,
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
        p.ramp(
            sq,
            false,
            &[
                rgb(0xff3b30),
                rgb(0xffd60a),
                rgb(0x34c759),
                rgb(0x2080f0),
                rgb(0xaf52de),
            ],
        );
        p.border(sq, pal.border, 1.0);
    }

    if st.tool != 0 {
        let slider = slider_rect(&layout, false);
        let range = value_range(st);
        let val = current_value(st);
        let shape_mode = is_effect_shape_mode(st);
        let is_blur = hud_effect_is_blur(st.effect);
        if layout.top_colors {
            for (i, n) in presets(st).into_iter().enumerate() {
                let r = layout.preset_box(i);
                let active = val == n;
                let enabled = (range.min..=range.max).contains(&n);
                if active {
                    p.rect(r, pal.accent_tint);
                    p.border(r, pal.accent, 1.0);
                }
                let s = 3.5 + i as f32 * 2.5;
                let c = if !enabled {
                    pal.divider
                } else if active {
                    pal.accent
                } else {
                    pal.ink
                };
                p.rect(centered(r, s), c);
            }
        } else {
            p.text(
                fonts_ref,
                if shape_mode {
                    if is_blur { "强度" } else { "块大小" }
                } else if matches!(st.tool, 10 | 11) {
                    "字号"
                } else {
                    "粗细"
                },
                b.x + 10.0,
                slider.y + 5.0,
                11.5,
                pal.muted,
            );
        }
        draw_slider(
            &mut p,
            slider,
            val as f32,
            range.min as f32,
            range.max as f32,
            &pal,
        );
        let input_slot = if shape_mode { 2 } else { 1 };
        let num_box = number_rect(&layout, false);
        p.rect(num_box, pal.input_bg);
        p.border(
            num_box,
            if st.number_input_active == input_slot {
                pal.accent
            } else {
                pal.border
            },
            1.0,
        );
        let num_str = if st.number_input_active == input_slot {
            unsafe { st.number_input_text.as_str() }.to_owned()
        } else {
            val.to_string()
        };
        let nw = measure_w(fonts_ref, &num_str, 11.5, num_box.width);
        p.text(
            fonts_ref,
            &num_str,
            num_box.x + (num_box.width - nw) * 0.5,
            num_box.y + 5.5,
            11.5,
            pal.ink,
        );
        if layout.top_colors && st.tool == 8 {
            let mut tx = num_box.x + num_box.width + 6.0;
            if shape_mode && !is_blur {
                p.text(fonts_ref, "px", tx, num_box.y + 5.5, 11.0, pal.muted);
                tx += 20.0;
            } else {
                tx += 4.0;
            }
            let eff = if is_blur { "高斯模糊" } else { "马赛克" };
            let label = match hud_effect_shape(st.effect) {
                HUD_EFFECT_SHAPE_RECT => format!("{eff} · 矩形"),
                HUD_EFFECT_SHAPE_SQUARE => format!("{eff} · 方形"),
                HUD_EFFECT_SHAPE_CIRCLE => format!("{eff} · 圆形"),
                HUD_EFFECT_SHAPE_ELLIPSE => format!("{eff} · 椭圆"),
                _ => eff.into(),
            };
            p.text(fonts_ref, &label, tx, num_box.y + 5.5, 11.5, pal.muted);
        }

        if is_effect_brush(st) {
            let sr = slider_rect(&layout, true);
            p.text(
                fonts_ref,
                if is_blur { "强度" } else { "块大小" },
                b.x + 10.0,
                sr.y + 5.5,
                11.5,
                pal.muted,
            );
            draw_slider(
                &mut p,
                sr,
                st.strength as f32,
                st.blur_strength_range.min as f32,
                st.blur_strength_range.max as f32,
                &pal,
            );
            let sn = number_rect(&layout, true);
            p.rect(sn, pal.input_bg);
            p.border(
                sn,
                if st.number_input_active == 2 {
                    pal.accent
                } else {
                    pal.border
                },
                1.0,
            );
            let s_str = if st.number_input_active == 2 {
                unsafe { st.number_input_text.as_str() }.to_owned()
            } else {
                st.strength.to_string()
            };
            let sw = measure_w(fonts_ref, &s_str, 11.5, sn.width);
            p.text(
                fonts_ref,
                &s_str,
                sn.x + (sn.width - sw) * 0.5,
                sn.y + 5.5,
                11.5,
                pal.ink,
            );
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
            p.rect(r, if active { pal.accent } else { pal.sub_bg });
            p.border(r, if active { pal.accent } else { pal.border }, 1.0);
            let label = if custom { "自定义" } else { "色板" };
            let lw = measure_w(fonts_ref, label, 12.0, r.width);
            p.text(
                fonts_ref,
                label,
                r.x + (r.width - lw) * 0.5,
                r.y + 6.5,
                12.0,
                if active { WHITE } else { pal.ink },
            );
        }
        let eye = picker_control(m, HUD_PICK_SAMPLE, 0);
        p.rect(eye, if eye.contains(pointer) { pal.hover } else { pal.sub_bg });
        p.border(eye, pal.border, 1.0);
        p.icon("pipette", centered(eye, 16.0), pal.ink);
        let current = st.color.to_array();
        if st.picker_custom {
            let hsv = st.picker_hsv.to_array();
            let sv = picker_control(m, HUD_PICK_ADJUST, u32::from(HUD_TRACK_SV));
            p.ramp(sv, false, &[WHITE, from_hsv([hsv[0], 1.0, 1.0], 255)]);
            p.ramp(sv, true, &[[0; 4], rgb(0)]);
            p.border(sv, pal.border, 1.0);
            // SV 方形准星。
            let cx = sv.x + hsv[1].clamp(0.0, 1.0) * sv.width;
            let cy = sv.y + (1.0 - hsv[2].clamp(0.0, 1.0)) * sv.height;
            let cur = HudRectF { x: cx - 4.0, y: cy - 4.0, width: 8.0, height: 8.0 };
            p.border(cur, WHITE, 1.5);
            p.border(cur.inset(-1.0), rgb(0), 1.0);

            let hue = picker_control(m, HUD_PICK_ADJUST, u32::from(HUD_TRACK_HUE));
            let hues = [0., 60., 120., 180., 240., 300., 360.].map(|h| from_hsv([h, 1.0, 1.0], 255));
            p.ramp(hue, false, &hues);
            p.border(hue, pal.border, 1.0);
            let hx = hue.x + (hsv[0] / 360.0).clamp(0.0, 1.0) * hue.width;
            let hbar = HudRectF { x: hx - 2.0, y: hue.y - 1.0, width: 4.0, height: hue.height + 2.0 };
            p.rect(hbar, WHITE);
            p.border(hbar, rgb(0), 1.0);
        } else {
            for (i, &c) in SWATCHES.iter().enumerate() {
                let r = picker_control(m, HUD_PICK_SWATCH, i as u32);
                p.rect(r, c);
                let sel_c = current[..3] == c[..3];
                p.border(
                    r,
                    if sel_c { pal.accent } else { pal.border },
                    if sel_c { 2.0 } else { 1.0 },
                );
            }
        }
        p.text(fonts_ref, "最近", m.x + 10.0, m.y + 183.0, 11.5, pal.muted);
        let recent = if st.picker_recent_len == 0 || st.picker_recent_ptr.is_null() {
            &[][..]
        } else {
            unsafe { core::slice::from_raw_parts(st.picker_recent_ptr, st.picker_recent_len) }
        };
        for i in 0..7 {
            let r = picker_control(m, HUD_PICK_RECENT, i as u32);
            if let Some(&c) = recent.get(i) {
                p.checker(r, 5.5);
                p.rect(r, c.to_array());
            } else {
                p.rect(r, pal.sub_bg);
            }
            p.border(r, pal.border, 1.0);
        }
        let hex_r = picker_control(m, HUD_PICK_INPUT, u32::from(HUD_FIELD_HEX));
        p.rect(hex_r, pal.input_bg);
        p.border(
            hex_r,
            if st.picker_input_field == HUD_FIELD_HEX {
                pal.accent
            } else {
                pal.border
            },
            1.0,
        );
        let hex_val = format!(
            "#{}",
            if st.picker_input_field == HUD_FIELD_HEX {
                unsafe { st.picker_input_text.as_str() }.to_owned()
            } else {
                hex(current)
            }
        );
        p.text(fonts_ref, &hex_val, hex_r.x + 8.0, hex_r.y + 6.5, 12.0, pal.ink);
        let copy_r = picker_control(m, HUD_PICK_COPY, 0);
        p.rect(copy_r, if copy_r.contains(pointer) { pal.hover } else { pal.sub_bg });
        p.border(copy_r, pal.border, 1.0);
        p.icon("copy", centered(copy_r, 15.0), pal.ink);

        let alpha_r = picker_control(m, HUD_PICK_ADJUST, u32::from(HUD_TRACK_ALPHA));
        p.checker(alpha_r, 6.5);
        p.ramp(
            alpha_r,
            false,
            &[
                [current[0], current[1], current[2], 0],
                [current[0], current[1], current[2], 255],
            ],
        );
        p.border(alpha_r, pal.border, 1.0);
        let ax = alpha_r.x + (f32::from(current[3]) / 255.0) * alpha_r.width;
        let abar = HudRectF {
            x: ax - 2.0,
            y: alpha_r.y - 1.0,
            width: 4.0,
            height: alpha_r.height + 2.0,
        };
        p.rect(abar, WHITE);
        p.border(abar, rgb(0), 1.0);

        let op_r = picker_control(m, HUD_PICK_INPUT, u32::from(HUD_FIELD_OPACITY));
        p.rect(op_r, pal.input_bg);
        p.border(
            op_r,
            if st.picker_input_field == HUD_FIELD_OPACITY {
                pal.accent
            } else {
                pal.border
            },
            1.0,
        );
        let op_str = format!(
            "{}%",
            if st.picker_input_field == HUD_FIELD_OPACITY {
                unsafe { st.picker_input_text.as_str() }.to_owned()
            } else {
                opacity(current[3]).to_string()
            }
        );
        p.text(fonts_ref, &op_str, op_r.x + 7.0, op_r.y + 6.5, 12.0, pal.ink);
    } else if st.menu == HUD_MENU_EFFECTS {
        let is_blur = hud_effect_is_blur(st.effect);
        let active_shape = hud_effect_shape(st.effect);
        for (blur, label) in [(false, "马赛克"), (true, "高斯模糊")] {
            let r = effect_tab_box(m, blur);
            let selected = is_blur == blur;
            let is_hover = r.contains(pointer);
            if is_hover && !selected {
                p.rect(r, pal.hover);
            } else if selected {
                p.rect(r, pal.accent);
            } else {
                p.rect(r, pal.sub_bg);
            }
            p.border(r, if selected { pal.accent } else { pal.border }, 1.0);
            let lw = measure_w(fonts_ref, label, 11.5, r.width);
            p.text(
                fonts_ref,
                label,
                r.x + (r.width - lw) * 0.5,
                r.y + 6.5,
                11.5,
                if selected { WHITE } else { pal.ink },
            );
        }
        p.rect(
            HudRectF {
                x: m.x + 4.0,
                y: m.y + 34.0,
                width: m.width - 8.0,
                height: 1.0,
            },
            pal.divider,
        );
        let shapes = [
            ("画笔", "pen", HUD_EFFECT_SHAPE_BRUSH),
            ("矩形", "shape-rectangle", HUD_EFFECT_SHAPE_RECT),
            ("方形", "shape-square", HUD_EFFECT_SHAPE_SQUARE),
            ("圆形", "shape-circle", HUD_EFFECT_SHAPE_CIRCLE),
            ("椭圆", "shape-ellipse", HUD_EFFECT_SHAPE_ELLIPSE),
        ];
        for (i, (label, icon, shape_id)) in shapes.into_iter().enumerate() {
            let r = effect_shape_box(m, i);
            let is_hover = r.contains(pointer);
            let selected = active_shape == shape_id;
            if is_hover {
                p.rect(r, pal.accent);
            } else if selected {
                p.rect(r, pal.accent_tint);
                p.rect(
                    HudRectF {
                        x: r.x,
                        y: r.y,
                        width: 2.5,
                        height: r.height,
                    },
                    pal.accent,
                );
            }
            let fg = if is_hover {
                WHITE
            } else if selected {
                pal.accent
            } else {
                pal.ink
            };
            p.icon(
                icon,
                HudRectF {
                    x: r.x + 10.0,
                    y: r.y + 6.0,
                    width: 16.0,
                    height: 16.0,
                },
                fg,
            );
            p.text(fonts_ref, label, r.x + 34.0, r.y + 7.5, 12.0, fg);
        }
    } else {
        let items: &[(&str, &str, bool)] = &[
            ("矩形", "shape-rectangle", st.shape == 2),
            ("圆形", "shape-circle", st.shape == 14),
            ("方形", "shape-square", st.shape == 13),
            ("直线", "shape-line", st.shape == 4),
            ("箭头", "shape-arrow", st.shape == 5),
        ];
        for (i, (label, icon, selected)) in items.iter().enumerate() {
            let r = menu_item_box(m, i);
            let is_hover = r.contains(pointer);
            if is_hover {
                p.rect(r, pal.accent);
            } else if *selected {
                p.rect(r, pal.accent_tint);
                p.rect(
                    HudRectF {
                        x: r.x,
                        y: r.y,
                        width: 2.5,
                        height: r.height,
                    },
                    pal.accent,
                );
            }
            let fg = if is_hover {
                WHITE
            } else if *selected {
                pal.accent
            } else {
                pal.ink
            };
            p.icon(
                icon,
                HudRectF {
                    x: r.x + 8.0,
                    y: r.y + 5.5,
                    width: 17.0,
                    height: 17.0,
                },
                fg,
            );
            p.text(fonts_ref, label, r.x + 32.0, r.y + 7.5, 12.0, fg);
        }
    }
    true
}

static SNIPASTE_HUD_V1: BabryHudV1 = BabryHudV1 {
    abi_version: BABRY_HUD_ABI_VERSION,
    id: HudStrC::from_str("snipaste"),
    name: HudStrC::from_str("Snipaste 经典"),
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
    &SNIPASTE_HUD_V1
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
    use super::*;
    use babry_hud_protocol::{HudGlyphSinkFn, HudTextMetricsC};
    use tiny_skia::Pixmap;

    fn with_test_fonts<T>(draw: impl FnOnce(&HudFontApiC) -> T) -> (T, u32) {
        extern "C" fn measure(_: *mut c_void, _: HudStrC, _: f32, _: f32) -> HudTextMetricsC {
            HudTextMetricsC::default()
        }

        extern "C" fn outline(
            ctx: *mut c_void,
            text: HudStrC,
            x: f32,
            y: f32,
            _: f32,
            _: f32,
            sink: HudGlyphSinkFn,
            data: *mut c_void,
        ) -> HudSizeF {
            // ctx 指向 with_test_fonts 在同步绘制期间持有的计数器。
            unsafe { *ctx.cast::<u32>() += 1 };
            let verb = |verb, points| HudPathVerbC {
                verb,
                points,
                _pad: [0; 3],
            };
            for (i, ch) in unsafe { text.as_str() }.chars().enumerate() {
                let x = x + 12.0 * i as f32;
                // 两个字形的实际纵向范围分别为 4..10 和 8..14，控制点在轮廓之外。
                let (start, curve) = match ch {
                    '形' => (
                        y + 10.0,
                        verb(
                            HUD_VERB_QUAD_TO,
                            [x + 4.0, y - 2.0, x + 8.0, y + 10.0, 0.0, 0.0],
                        ),
                    ),
                    'g' => (
                        y + 8.0,
                        verb(
                            HUD_VERB_CUBIC_TO,
                            [x, y + 16.0, x + 8.0, y + 16.0, x + 8.0, y + 8.0],
                        ),
                    ),
                    _ => continue,
                };
                let path = [
                    verb(HUD_VERB_MOVE_TO, [x, start, 0.0, 0.0, 0.0, 0.0]),
                    curve,
                    verb(HUD_VERB_CLOSE, [0.0; 6]),
                ];
                sink(data, path.as_ptr(), path.len());
            }
            HudSizeF::default()
        }

        let mut calls = 0u32;
        let fonts = HudFontApiC {
            ctx: core::ptr::from_mut(&mut calls).cast(),
            measure,
            outline,
        };
        (draw(&fonts), calls)
    }

    fn tooltip_pixels(
        fonts: *const HudFontApiC,
        text: &str,
        height: f32,
        scale: f32,
        dark: bool,
    ) -> Pixmap {
        let b = HudRectF {
            x: 40.0,
            y: 80.0,
            width: 32.0,
            height,
        };
        let mut image = Pixmap::new(64, 60).unwrap();
        let mut canvas = HudCanvasC {
            len: image.data().len(),
            width: image.width(),
            height: image.height(),
            data: image.data_mut().as_mut_ptr(),
            sx: scale,
            sy: scale,
            kx: 0.0,
            ky: 0.0,
            tx: -b.x * scale,
            ty: -b.y * scale,
        };
        assert!(s_draw_tooltip(
            &mut canvas,
            b,
            HudStrC::from_str(text),
            fonts,
            core::ptr::null(),
            dark,
        ));
        image
    }

    fn ink_rows(image: &Pixmap, column: u32) -> std::ops::Range<u32> {
        // 同一行的左侧内边距作为背景，排除边框，避免依赖主题配色。
        let mut rows = (0..image.height()).filter(|&y| image.pixel(column, y) != image.pixel(3, y));
        let top = rows.next().expect("未绘制字形");
        let bottom = rows.next_back().unwrap_or(top);
        top..bottom + 1
    }

    #[test]
    fn tooltip_centers_the_whole_line_and_preserves_glyph_offsets() {
        let (single, _) = with_test_fonts(|fonts| tooltip_pixels(fonts, "形", 22.0, 1.0, false));
        assert_eq!(ink_rows(&single, 11), 8..14);
        // 两个字形合起来覆盖 4..14，在 22 px 框内应一起下移 2 px，分别覆盖 6..12 和 10..16。
        // 加上 7 px 左边距后，沿两个字形的中线 x = 11 和 x = 23 检查实际着色的像素行。
        for (height, scale, first, second) in [
            (22.0, 1.0, 6..12, 10..16),
            (22.0, 1.25, 7..15, 12..20),
            (30.0, 1.5, 15..24, 21..30),
            (30.0, 2.0, 20..32, 28..40),
        ] {
            for dark in [false, true] {
                let (image, calls) =
                    with_test_fonts(|fonts| tooltip_pixels(fonts, "形g", height, scale, dark));
                assert_eq!(calls, 1);
                assert_eq!(ink_rows(&image, (11.0 * scale) as u32), first);
                assert_eq!(ink_rows(&image, (23.0 * scale) as u32), second);
            }
        }
    }

    #[test]
    fn tooltip_without_outlines_keeps_its_background() {
        let blank = tooltip_pixels(core::ptr::null(), "形", 22.0, 1.0, false);
        assert_ne!(blank.pixel(11, 11).unwrap().alpha(), 0);
        with_test_fonts(|fonts| {
            assert_eq!(tooltip_pixels(fonts, "", 22.0, 1.0, false), blank);
            assert_eq!(tooltip_pixels(fonts, " ", 22.0, 1.0, false), blank);
        });
    }

    #[test]
    fn ordinary_text_keeps_its_explicit_origin() {
        let mut image = Pixmap::new(32, 22).unwrap();
        let mut p = Painter {
            pm: image.as_mut(),
            transform: Transform::identity(),
        };
        with_test_fonts(|fonts| p.text(Some(fonts), "形", 7.0, 2.0, 11.5, WHITE));
        assert_eq!(ink_rows(&image, 11), 6..12);
    }

    #[test]
    fn snipaste_hud_properties_and_sharp_handle_pixels() {
        assert_eq!(s_shadow_margin(), 3.0);
        assert!(!s_needs_backdrop());
        assert_eq!(s_selection_border(false).to_array(), [32, 128, 240, 255]);
        assert_eq!(s_selection_border(true).to_array(), [59, 158, 255, 255]);

        // 校验白底蓝框 0px 方形角点控制柄。
        let mut buf = vec![0u8; 20 * 20 * 4];
        let mut canvas = HudCanvasC {
            data: buf.as_mut_ptr(),
            len: buf.len(),
            width: 20,
            height: 20,
            sx: 1.0,
            kx: 0.0,
            ky: 0.0,
            sy: 1.0,
            tx: 0.0,
            ty: 0.0,
        };
        let handle = HudRectF {
            x: 4.0,
            y: 4.0,
            width: 8.0,
            height: 8.0,
        };
        assert!(s_draw_handle(&mut canvas, handle, false));
        // 中心像素应为纯白。
        let center = (8 * 20 + 8) * 4;
        assert_eq!(&buf[center..center + 4], &[255, 255, 255, 255]);
        // 左上角 (4,4) 必须不透明且带经典蓝色描边（0px 直角）。
        let corner = (4 * 20 + 4) * 4;
        assert_eq!(buf[corner + 3], 255);
        assert!(buf[corner + 2] > buf[corner]);
    }

    fn toolbar_state(tool: u8) -> HudStateC {
        let range = HudToolRangeC {
            min: 1,
            max: 64,
            default_val: 4,
        };
        let strength_range = HudToolRangeC {
            min: 4,
            max: 32,
            default_val: 8,
        };
        HudStateC {
            editing: true,
            dark: false,
            tool,
            shape: 2,
            effect: 0,
            menu: HUD_MENU_NONE,
            ocr_enabled: false,
            ocr_busy: false,
            longshot: false,
            trim_state: 0,
            has_toolbar_position: false,
            number_input_active: 0,
            toolbar_position: HudPointF::default(),
            grid: 1.0,
            color: HudRgba::from_array([255, 0, 0, 255]),
            tool_ranges: [range; 12],
            tool_values: [4; 12],
            blur_strength_range: strength_range,
            strength: 10,
            next_number: 1,
            pointer: HudPointD { x: -1.0, y: -1.0 },
            pressed: action_simple(0),
            number_input_text: HudStrC::default(),
            picker_custom: false,
            picker_sampling: false,
            picker_input_field: 0,
            _pad: 0,
            picker_input_text: HudStrC::default(),
            picker_recent_ptr: core::ptr::null(),
            picker_recent_len: 0,
            picker_hsv: HudHsv::default(),
        }
    }

    #[test]
    fn snipaste_effects_menu_and_shape_strength_controls() {
        let make_state = |effect, menu| HudStateC {
            effect,
            menu,
            ..toolbar_state(8)
        };
        let screen = (1280, 720);
        let sel = HudRectF {
            x: 100.0,
            y: 100.0,
            width: 800.0,
            height: 400.0,
        };

        // 效果下拉菜单：切换马赛克/高斯模糊标签时保持菜单展开，并保留当前形态。
        let open_st = make_state(hud_effect_pack(false, HUD_EFFECT_SHAPE_RECT), HUD_MENU_EFFECTS);
        let m = menu_box_impl(&open_st, screen, sel, HUD_MENU_EFFECTS);
        let blur_tab = effect_tab_box(m, true);
        let hit_blur = hit_impl(
            &open_st,
            screen,
            sel,
            (
                f64::from(blur_tab.x + blur_tab.width * 0.5),
                f64::from(blur_tab.y + blur_tab.height * 0.5),
            ),
        )
        .unwrap();
        assert_eq!(hit_blur.kind, HUD_ACTION_EFFECT);
        assert_eq!(
            hit_blur.u32_arg as u8,
            hud_effect_pack(true, HUD_EFFECT_SHAPE_RECT) | HUD_EFFECT_KEEP_MENU
        );

        let mosaic_tab = effect_tab_box(m, false);
        let hit_mosaic = hit_impl(
            &open_st,
            screen,
            sel,
            (
                f64::from(mosaic_tab.x + mosaic_tab.width * 0.5),
                f64::from(mosaic_tab.y + mosaic_tab.height * 0.5),
            ),
        )
        .unwrap();
        assert_eq!(
            hit_mosaic.u32_arg as u8,
            hud_effect_pack(false, HUD_EFFECT_SHAPE_RECT) | HUD_EFFECT_KEEP_MENU
        );

        // 五种形态行点击后关闭菜单（KEEP_MENU == 0）并返回对应编码。
        for (i, shape) in [
            HUD_EFFECT_SHAPE_BRUSH,
            HUD_EFFECT_SHAPE_RECT,
            HUD_EFFECT_SHAPE_SQUARE,
            HUD_EFFECT_SHAPE_CIRCLE,
            HUD_EFFECT_SHAPE_ELLIPSE,
        ]
        .into_iter()
        .enumerate()
        {
            let row = effect_shape_box(m, i);
            let act = hit_impl(
                &open_st,
                screen,
                sel,
                (
                    f64::from(row.x + row.width * 0.5),
                    f64::from(row.y + row.height * 0.5),
                ),
            )
            .unwrap();
            assert_eq!(act.kind, HUD_ACTION_EFFECT);
            assert_eq!(act.u32_arg as u8, hud_effect_pack(false, shape));
            assert_eq!(act.u32_arg as u8 & HUD_EFFECT_KEEP_MENU, 0);
        }

        // 画笔模式（马赛克与高斯模糊）均包含第二行强度滑块；形状模式收口为单行强度滑块。
        let mosaic_brush = make_state(hud_effect_pack(false, HUD_EFFECT_SHAPE_BRUSH), HUD_MENU_NONE);
        let blur_brush = make_state(hud_effect_pack(true, HUD_EFFECT_SHAPE_BRUSH), HUD_MENU_NONE);
        let rect_shape = make_state(hud_effect_pack(false, HUD_EFFECT_SHAPE_RECT), HUD_MENU_NONE);
        let ellipse_shape = make_state(hud_effect_pack(true, HUD_EFFECT_SHAPE_ELLIPSE), HUD_MENU_NONE);
        let mb_layout = compute_layout(&mosaic_brush, screen, sel);
        let bb_layout = compute_layout(&blur_brush, screen, sel);
        let rs_layout = compute_layout(&rect_shape, screen, sel);
        let es_layout = compute_layout(&ellipse_shape, screen, sel);
        assert_eq!(mb_layout.bounds.height, bb_layout.bounds.height);
        assert_eq!(rs_layout.bounds.height, es_layout.bounds.height);
        assert_eq!(mb_layout.bounds.height, rs_layout.bounds.height + 32.0);

        let sr = slider_rect(&rs_layout, false);
        let sn = number_rect(&rs_layout, false);
        assert_eq!(
            hit_impl(
                &rect_shape,
                screen,
                sel,
                (f64::from(sr.x + 10.0), f64::from(sr.y + 10.0))
            )
            .unwrap()
            .kind,
            HUD_ACTION_STRENGTH
        );
        assert_eq!(
            hit_impl(
                &rect_shape,
                screen,
                sel,
                (f64::from(sn.x + 10.0), f64::from(sn.y + 10.0))
            )
            .unwrap()
            .kind,
            HUD_ACTION_STRENGTH_NUMBER
        );
    }

    #[test]
    fn compact_colors_wrap_only_when_the_full_row_does_not_fit() {
        for width in [320, 360, 386, 400, 409, 410, 420, 640] {
            let screen = (width, 640);
            let sel = HudRectF {
                width: width as f32,
                height: 640.0,
                ..HudRectF::default()
            };
            for ocr_enabled in [false, true] {
                let st = HudStateC {
                    ocr_enabled,
                    ..toolbar_state(1)
                };
                let layout = compute_layout(&st, screen, sel);
                let b = layout.bounds;
                let first = layout.color_box(0);
                let more = layout.color_box(QUICK_COLORS.len());
                let number = number_rect(&layout, false);
                assert_eq!((more.width, more.height), (25.0, 28.0));
                for (i, c) in QUICK_COLORS.into_iter().enumerate() {
                    let r = layout.color_box(i);
                    let p = (f64::from(r.x + 0.5), f64::from(r.y + 0.5));
                    assert_eq!(hit_impl(&st, screen, sel, p), Some(action_color(c)));
                }
                let edge = (
                    f64::from(more.x + more.width - 0.5),
                    f64::from(more.y + 0.5),
                );
                assert_eq!(
                    hit_impl(&st, screen, sel, edge),
                    Some(action_open(HUD_MENU_COLORS))
                );
                if width < 410 {
                    assert_eq!(b.height, 140.0);
                    assert_eq!(first.x - b.x, b.x + b.width - more.x - more.width);
                    assert!(first.y >= number.y + number.height);
                } else {
                    assert!(first.x >= number.x + number.width);
                    assert!(
                        first.y <= number.y && first.y + first.height >= number.y + number.height
                    );
                }
            }
        }
    }

    #[test]
    fn toolbar_controls_do_not_overlap_or_lose_their_edges() {
        for width in [320, 360, 409, 410, 480, 640, 687, 1440] {
            let screen = (width, 640);
            let sel = HudRectF::default();
            for tool in [1, 8, 10] {
                let st = HudStateC {
                    ocr_enabled: true,
                    ..toolbar_state(tool)
                };
                let layout = compute_layout(&st, screen, sel);
                let controls = controls_from(&st, &layout);
                for (i, &(r, action)) in controls.iter().enumerate() {
                    for &(other, _) in &controls[..i] {
                        assert!(
                            r.x + r.width <= other.x
                                || other.x + other.width <= r.x
                                || r.y + r.height <= other.y
                                || other.y + other.height <= r.y,
                            "width={width}, tool={tool}, {r:?} overlaps {other:?}"
                        );
                    }
                    // 四角都要命中，避免漏掉 409 px 屏幕上最右侧 1 px 被裁切的情况。
                    for x in [r.x + 0.5, r.x + r.width - 0.5] {
                        for y in [r.y + 0.5, r.y + r.height - 0.5] {
                            assert_eq!(
                                hit_impl(&st, screen, sel, (f64::from(x), f64::from(y))),
                                Some(action),
                                "width={width}, tool={tool}, {r:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn narrow_colors_follow_effect_controls_even_at_the_screen_edge() {
        let screen = (360, 640);
        let sel = HudRectF::default();
        for blur in [false, true] {
            for shape in [HUD_EFFECT_SHAPE_BRUSH, HUD_EFFECT_SHAPE_RECT] {
                let st = HudStateC {
                    effect: hud_effect_pack(blur, shape),
                    has_toolbar_position: true,
                    toolbar_position: HudPointF { x: 360.0, y: 640.0 },
                    grid: 4.0,
                    ..toolbar_state(8)
                };
                let layout = compute_layout(&st, screen, sel);
                let brush = shape == HUD_EFFECT_SHAPE_BRUSH;
                let slider = slider_rect(&layout, brush);
                let number = number_rect(&layout, brush);
                let colors = layout.color_box(0);
                assert!(colors.y >= number.y + number.height);
                assert!(colors.y + colors.height <= layout.bounds.y + layout.bounds.height);
                assert!(layout.bounds.y + layout.bounds.height <= 640.0);
                for (r, kind) in [
                    (slider, HUD_ACTION_STRENGTH),
                    (number, HUD_ACTION_STRENGTH_NUMBER),
                ] {
                    let p = (f64::from(r.x + 1.0), f64::from(r.y + 1.0));
                    assert_eq!(hit_impl(&st, screen, sel, p), Some(action_simple(kind)));
                }
            }
        }
    }

    #[test]
    fn narrow_palette_opens_from_the_bottom_row_and_keeps_the_eyedropper_reachable() {
        let screen = (360, 640);
        let sel = HudRectF::default();
        let mut st = toolbar_state(0);
        let idle = compute_layout(&st, screen, sel);
        assert_eq!(idle.bounds.height, 72.0);
        st.tool = 1;
        let bar = compute_layout(&st, screen, sel).bounds;
        // 360 px 屏幕居中放置 6 个 25 px 的入口，白色和调色板位于最后两格。
        let y = f64::from(bar.y + bar.height - 17.0);
        assert_eq!(
            hit_impl(&st, screen, sel, (217.5, y)),
            Some(action_color(WHITE))
        );
        assert_eq!(
            hit_impl(&st, screen, sel, (242.5, y)),
            Some(action_open(HUD_MENU_COLORS))
        );
        st.menu = HUD_MENU_COLORS;
        let menu = menu_box_impl(&st, screen, sel, st.menu);
        assert!(menu.x >= 0.0 && menu.x + menu.width <= 360.0);
        assert!(menu.y >= bar.y + bar.height && menu.y + menu.height <= 640.0);
        let p = (f64::from(menu.x + 275.0), f64::from(menu.y + 23.0));
        let hit = hit_impl(&st, screen, sel, p).unwrap();
        assert_eq!(
            (hit.kind, hit.subkind),
            (HUD_ACTION_PICKER, HUD_PICK_SAMPLE)
        );
    }

    #[test]
    fn palette_keeps_its_button_clickable_when_neither_side_fits() {
        for (screen, tool, y, above) in [
            ((360, 640), 8, 240.0, true),
            ((400, 390), 1, 244.0, true),
            // 下方只压住边框时仍可向下弹出，压到颜色按钮时改为向上。
            ((360, 640), 8, 217.0, false),
            ((360, 640), 8, 222.0, true),
        ] {
            let sel = HudRectF::default();
            let mut st = HudStateC {
                has_toolbar_position: true,
                toolbar_position: HudPointF { x: 4.0, y },
                ..toolbar_state(tool)
            };
            let layout = compute_layout(&st, screen, sel);
            let more = layout.color_box(QUICK_COLORS.len());
            let open = action_open(HUD_MENU_COLORS);
            let p = (
                f64::from(more.x + more.width * 0.5),
                f64::from(more.y + more.height * 0.5),
            );
            assert_eq!(hit_impl(&st, screen, sel, p), Some(open));
            st.menu = HUD_MENU_COLORS;
            let menu = menu_box_impl(&st, screen, sel, st.menu);
            // 再点原位置应关闭调色板，不能命中面板内的透明度滑块。
            assert_eq!(hit_impl(&st, screen, sel, p), Some(open));
            assert_eq!(menu.y < layout.bounds.y, above);
            assert!(menu.y + menu.height <= more.y || menu.y >= more.y + more.height);
            assert!(menu.y >= 0.0 && menu.y + menu.height <= screen.1 as f32);
        }
    }
}
