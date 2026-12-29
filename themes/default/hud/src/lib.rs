//! Babry 默认磨砂玻璃原生 HUD 插件实现（`BabryHudV1`）。
//!
//! 本 crate 仅通过 `babry-hud-protocol` 定义的 C-ABI 数据结构与字体回调完成布局、
//! 命中测试与像素光栅化，既可被 `babry-hud-default-plugin` 导出为独立的
//! `libbabry_hud.so` 动态库，也可作为单文件二进制未安装外部主题目录时的内置回退。
use babry_hud_protocol::{
    BABRY_HUD_ABI_VERSION, BabryHudV1, HUD_ACTION_BLANK, HUD_ACTION_CANCEL, HUD_ACTION_COLOR,
    HUD_ACTION_COPY, HUD_ACTION_DISMISS, HUD_ACTION_EFFECT, HUD_ACTION_GRIP, HUD_ACTION_LONGSHOT,
    HUD_ACTION_NONE, HUD_ACTION_NUMBER, HUD_ACTION_OCR, HUD_ACTION_OPEN, HUD_ACTION_PIN,
    HUD_ACTION_PRESET, HUD_ACTION_REDO, HUD_ACTION_SAVE, HUD_ACTION_SHAPE, HUD_ACTION_STRENGTH,
    HUD_ACTION_STRENGTH_NUMBER, HUD_ACTION_TOOL, HUD_ACTION_UNDO, HUD_ACTION_WIDTH,
    HUD_BACKDROP_LIVE_FRAME, HUD_BACKDROP_SHM_BGRA, HUD_EFFECT_KEEP_MENU,
    HUD_EFFECT_SHAPE_BRUSH, HUD_EFFECT_SHAPE_CIRCLE, HUD_EFFECT_SHAPE_ELLIPSE,
    HUD_EFFECT_SHAPE_RECT, HUD_EFFECT_SHAPE_SQUARE, HUD_MENU_COLORS, HUD_MENU_EFFECTS,
    HUD_MENU_NONE, HUD_MENU_SHAPES, HUD_NOTICE_ERROR, HUD_NOTICE_SUCCESS, HUD_VERB_CLOSE,
    HUD_VERB_CUBIC_TO, HUD_VERB_LINE_TO, HUD_VERB_MOVE_TO, HUD_VERB_QUAD_TO, HudActionC,
    HudBackdropC, HudCanvasC, HudFontApiC, HudHsv, HudPathVerbC, HudPointD, HudPointF, HudRectF,
    HudRgba, HudSizeF, HudSizeU, HudStateC, HudStrC, HudToolRangeC, hud_effect_is_blur,
    hud_effect_pack, hud_effect_shape,
};
use core::ffi::c_void;
use std::sync::OnceLock;
use svgtypes::{SimplePathSegment, SimplifyingPathParser};
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path,
    PathBuilder, Pattern, Pixmap, PixmapMut, Point, SpreadMode, Stroke, Transform,
};

pub mod color_paint;
mod icons;

pub type ColorValue = [u8; 4];
pub(crate) const WHITE: ColorValue = [255, 255, 255, 255];

pub const SHADOW_MARGIN: f32 = 12.0;
pub const CONTEXT_ITEM: f32 = 32.0;
pub const CONTEXT_WIDTH: f32 = 156.0;
const CONTEXT_PADDING: f32 = 6.0;

pub const QUICK_COLORS: [ColorValue; 5] = [
    [255, 59, 48, 255],
    [255, 214, 10, 255],
    [10, 132, 255, 255],
    [52, 199, 89, 255],
    WHITE,
];

// 同一套选中色用于深色工具栏、菜单和取色器，实际标注色由 QUICK_COLORS 等单独提供。
const DARK_ACCENT: ColorValue = [139, 182, 223, 255];
const DARK_SELECTED: ColorValue = [51, 76, 100, 255];
const DARK_ON_SELECTED: ColorValue = [206, 227, 250, 255];

pub(crate) struct UiPalette {
    pub(crate) panel_top: ColorValue,
    pub(crate) panel_bottom: ColorValue,
    pub(crate) panel_outer_border: ColorValue,
    pub(crate) panel_inner_top: ColorValue,
    pub(crate) panel_inner_bottom: ColorValue,
    pub(crate) ink: ColorValue,
    pub(crate) muted: ColorValue,
    pub(crate) hover_muted: ColorValue,
    pub(crate) divider: ColorValue,
    pub(crate) active_ink: ColorValue,
    pub(crate) hover_bg: ColorValue,
    pub(crate) hover_border: ColorValue,
    pub(crate) tool_bg: ColorValue,
    pub(crate) tool_border: ColorValue,
    pub(crate) copy_hover_bg: ColorValue,
    pub(crate) longshot_top: ColorValue,
    pub(crate) longshot_bottom: ColorValue,
    pub(crate) longshot_border: ColorValue,
    pub(crate) longshot_ink: ColorValue,
    pub(crate) slider_track: ColorValue,
    pub(crate) slider_active: ColorValue,
    pub(crate) slider_knob_border: ColorValue,
    pub(crate) input_bg: ColorValue,
    pub(crate) input_border: ColorValue,
    pub(crate) input_focus_border: ColorValue,
    pub(crate) input_text: ColorValue,
    pub(crate) swatch_ring: ColorValue,
    pub(crate) snapped_top: ColorValue,
    pub(crate) snapped_bottom: ColorValue,
    pub(crate) snapped_border: ColorValue,
    pub(crate) snapped_text: ColorValue,
    pub(crate) menu_item_hover: ColorValue,
    pub(crate) menu_selected_top: ColorValue,
    pub(crate) menu_selected_bottom: ColorValue,
    pub(crate) menu_selected_border: ColorValue,
    pub(crate) danger_text: ColorValue,
    pub(crate) cancel_ink: ColorValue,
    pub(crate) cancel_hover_bg: ColorValue,
    pub(crate) picker_center: ColorValue,
    pub(crate) picker_track: ColorValue,
    pub(crate) picker_active: ColorValue,
    pub(crate) picker_ink: ColorValue,
    pub(crate) picker_edge: ColorValue,
}

impl UiPalette {
    pub(crate) fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                panel_top: [26, 28, 31, 236],
                panel_bottom: [20, 21, 23, 242],
                panel_outer_border: [0, 0, 0, 128],
                panel_inner_top: [162, 168, 176, 64],
                panel_inner_bottom: [224, 226, 230, 28],
                ink: [224, 226, 230, 255],
                muted: [162, 168, 176, 255],
                hover_muted: [187, 193, 201, 255],
                divider: [224, 226, 230, 36],
                active_ink: DARK_ON_SELECTED,
                hover_bg: [139, 182, 223, 30],
                hover_border: [139, 182, 223, 62],
                tool_bg: [51, 76, 100, 246],
                tool_border: [139, 182, 223, 235],
                copy_hover_bg: [142, 204, 171, 52],
                longshot_top: [231, 166, 191, 244],
                longshot_bottom: [217, 148, 176, 246],
                longshot_border: [248, 210, 225, 170],
                longshot_ink: [67, 39, 55, 255],
                slider_track: [119, 127, 139, 255],
                slider_active: DARK_ACCENT,
                slider_knob_border: [139, 182, 223, 190],
                input_bg: [20, 21, 23, 232],
                input_border: [162, 168, 176, 163],
                input_focus_border: DARK_ACCENT,
                input_text: [224, 226, 230, 255],
                swatch_ring: [224, 226, 230, 86],
                snapped_top: [142, 204, 171, 242],
                snapped_bottom: [120, 184, 151, 246],
                snapped_border: [192, 234, 211, 190],
                snapped_text: [17, 46, 35, 255],
                menu_item_hover: [139, 182, 223, 28],
                menu_selected_top: DARK_SELECTED,
                menu_selected_bottom: [45, 67, 91, 255],
                menu_selected_border: DARK_ACCENT,
                danger_text: [243, 160, 134, 255],
                cancel_ink: [243, 160, 134, 255],
                cancel_hover_bg: [243, 160, 134, 44],
                picker_center: [37, 40, 45, 255],
                picker_track: [37, 40, 45, 255],
                picker_active: DARK_SELECTED,
                picker_ink: DARK_ON_SELECTED,
                picker_edge: DARK_ACCENT,
            }
        } else {
            Self {
                panel_top: [248, 251, 255, 232],
                panel_bottom: [236, 243, 252, 240],
                panel_outer_border: [132, 158, 192, 125],
                panel_inner_top: [255, 255, 255, 230],
                panel_inner_bottom: [255, 255, 255, 95],
                ink: [26, 36, 52, 255],
                muted: [94, 108, 130, 255],
                hover_muted: [94, 108, 130, 255],
                divider: [26, 44, 72, 30],
                active_ink: [12, 30, 56, 255],
                hover_bg: [56, 132, 224, 24],
                hover_border: [56, 132, 224, 58],
                tool_bg: [56, 132, 224, 24],
                tool_border: [56, 132, 224, 58],
                copy_hover_bg: [176, 236, 204, 248],
                longshot_top: [230, 96, 136, 235],
                longshot_bottom: [204, 72, 114, 235],
                longshot_border: [255, 196, 214, 180],
                longshot_ink: WHITE,
                slider_track: [26, 44, 72, 36],
                slider_active: [56, 142, 232, 255],
                slider_knob_border: [56, 142, 232, 215],
                input_bg: [255, 255, 255, 235],
                input_border: [26, 44, 72, 44],
                input_focus_border: [56, 142, 232, 255],
                input_text: [24, 34, 48, 255],
                swatch_ring: [26, 44, 72, 64],
                snapped_top: [206, 248, 226, 246],
                snapped_bottom: [186, 240, 212, 248],
                snapped_border: [96, 198, 148, 200],
                snapped_text: [16, 62, 40, 255],
                menu_item_hover: [56, 132, 224, 24],
                menu_selected_top: [142, 202, 255, 240],
                menu_selected_bottom: [112, 182, 248, 240],
                menu_selected_border: [64, 140, 224, 145],
                danger_text: [186, 48, 92, 255],
                cancel_ink: [246, 89, 87, 255],
                cancel_hover_bg: [247, 152, 182, 48],
                picker_center: WHITE,
                picker_track: [26, 44, 72, 30],
                picker_active: WHITE,
                picker_ink: [26, 36, 52, 255],
                picker_edge: [26, 44, 72, 30],
            }
        }
    }
}

pub fn selection_border_rgba(dark: bool) -> ColorValue {
    if dark {
        DARK_ACCENT
    } else {
        [68, 152, 238, 255]
    }
}

fn highlight_color(mut color: ColorValue) -> ColorValue {
    color[3] = ((u16::from(color[3]) * 96 + 127) / 255) as u8;
    color
}

pub(crate) fn snap(value: f32, grid: f32) -> f32 {
    if grid > 1.0 {
        (value / grid).round() * grid
    } else {
        value.round()
    }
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

fn action_color(color: ColorValue) -> HudActionC {
    HudActionC {
        kind: HUD_ACTION_COLOR,
        subkind: 0,
        _pad: [0; 2],
        u32_arg: 0,
        color_arg: HudRgba::from_array(color),
    }
}

fn active_slot_index(tool: u8, effect: u8) -> Option<usize> {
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

fn is_effect_brush(state: &HudStateC) -> bool {
    state.tool == 8 && hud_effect_shape(state.effect) == HUD_EFFECT_SHAPE_BRUSH
}

fn is_effect_shape_mode(state: &HudStateC) -> bool {
    state.tool == 8 && hud_effect_shape(state.effect) != HUD_EFFECT_SHAPE_BRUSH
}

fn state_value_range(state: &HudStateC) -> HudToolRangeC {
    if is_effect_shape_mode(state) {
        return state.blur_strength_range;
    }
    active_slot_index(state.tool, state.effect)
        .map_or(state.tool_ranges[0], |idx| state.tool_ranges[idx])
}

fn state_value(state: &HudStateC) -> u32 {
    if is_effect_shape_mode(state) {
        return state.strength;
    }
    active_slot_index(state.tool, state.effect)
        .map_or(state.tool_ranges[0].default_val, |idx| state.tool_values[idx])
}

fn state_presets(state: &HudStateC) -> [u32; 4] {
    if is_effect_shape_mode(state) {
        if hud_effect_is_blur(state.effect) {
            [4, 8, 12, 18]
        } else {
            [6, 10, 16, 24]
        }
    } else if matches!(state.tool, 10 | 11) {
        [12, 18, 24, 36]
    } else {
        [2, 4, 8, 16]
    }
}

#[derive(Clone)]
struct ButtonSlot {
    rect: HudRectF,
    action: HudActionC,
    icon: &'static str,
    chevron: Option<(HudRectF, u8)>,
}

struct ToolbarLayout {
    bounds: HudRectF,
    grip: HudRectF,
    buttons: Vec<ButtonSlot>,
    dividers: Vec<f32>,
    shapes_anchor: f32,
    effects_anchor: f32,
    top_colors: bool,
    wrapped: bool,
}

impl ToolbarLayout {
    fn params_y(&self) -> f32 {
        self.bounds.y + 54. + if self.wrapped { 42. } else { 0. }
    }

    fn color_box(&self, index: usize) -> HudRectF {
        let (x, y, step) = if self.top_colors {
            (self.dividers[0] + 7., self.bounds.y + 9., 34.)
        } else if self.bounds.width < 464. {
            (
                self.bounds.x + (self.bounds.width - 204.) / 2.,
                self.params_y() + 40.,
                34.,
            )
        } else {
            (self.bounds.x + 274., self.params_y() - 2., 30.)
        };
        HudRectF {
            x: x + index as f32 * step,
            y,
            width: step,
            height: 34.,
        }
    }

    fn preset(&self, i: usize) -> HudRectF {
        HudRectF {
            x: self.params_x() - 70. + 26. * i as f32,
            y: self.params_y(),
            width: 26.,
            height: 28.,
        }
    }

    fn params_x(&self) -> f32 {
        self.bounds.x
            + if self.top_colors {
                (self.bounds.width - 348.) / 2. + 64.
            } else {
                0.
            }
    }
}

fn layout_spec(state: &HudStateC, screen: (u32, u32), selection: HudRectF) -> ToolbarLayout {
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

    let pad_x = 9.0_f32;
    let grip_w = 22.0_f32;
    let btn = 34.0_f32;
    let chev = 14.0_f32;
    let gap = 4.0_f32;
    let div_space = 13.0_f32;

    let mut content_w = pad_x + grip_w + gap;
    for (idx, item) in items.iter().enumerate() {
        match item {
            Some((_, _, menu)) => {
                content_w += btn + if menu.is_some() { chev } else { 0.0 };
                if idx + 1 < items.len() && items[idx + 1].is_some() {
                    content_w += gap;
                }
            }
            None => content_w += div_space,
        }
    }
    content_w += pad_x;

    let max_w = (screen.0 as f32 - 16.0).max(1.0);
    let palette_w = 34. * (QUICK_COLORS.len() + 1) as f32 + div_space;
    let top_colors = content_w + palette_w <= max_w;
    let width = (content_w + if top_colors { palette_w } else { 0. })
        .max(520.0)
        .min(max_w);
    let wrapped = content_w > max_w;
    let mut height = if state.tool == 0 {
        52.0
    } else if is_effect_brush(state) {
        136.0
    } else {
        94.0
    };
    if wrapped {
        height += 42.;
    }
    if state.tool != 0 && width < 464. {
        height += 42.;
    }
    let (raw_x, raw_y) = if state.has_toolbar_position {
        (state.toolbar_position.x, state.toolbar_position.y)
    } else {
        let below = selection.y + selection.height + 12.0;
        let above = selection.y - height - 12.0;
        let y = if below + height + 8.0 <= screen.1 as f32 {
            below
        } else if above >= 8.0 {
            above
        } else {
            (selection.y + selection.height - height - 12.0).max(8.0)
        };
        (selection.x + (selection.width - width) * 0.5, y)
    };
    let bounds = HudRectF {
        x: snap(
            raw_x.clamp(8.0, (screen.0 as f32 - width - 8.0).max(8.0)),
            state.grid,
        ),
        y: snap(
            raw_y.clamp(8.0, (screen.1 as f32 - height - 8.0).max(8.0)),
            state.grid,
        ),
        width,
        height,
    };

    let grip = HudRectF {
        x: bounds.x + pad_x,
        y: bounds.y + 9.0,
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
                buttons.push(ButtonSlot {
                    rect,
                    action: *action,
                    icon,
                    chevron,
                });
            }
            None if wrapped && row_y == grip.y => {
                cursor = bounds.x + pad_x;
                row_y += 42.;
            }
            None => {
                dividers.push(cursor + div_space * 0.5);
                cursor += div_space;
                if top_colors && dividers.len() == 1 {
                    cursor += palette_w;
                    dividers.push(cursor - div_space * 0.5);
                }
            }
        }
    }

    ToolbarLayout {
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

fn controls_from(state: &HudStateC, layout: &ToolbarLayout) -> Vec<(HudRectF, HudActionC)> {
    let b = layout.bounds;
    let mut controls = vec![(layout.grip, action_simple(HUD_ACTION_GRIP))];
    for slot in &layout.buttons {
        controls.push((slot.rect, slot.action));
        if let Some((chev_box, menu)) = slot.chevron {
            controls.push((chev_box, action_open(menu)));
        }
    }
    if state.tool != 0 || layout.top_colors {
        for (i, color) in QUICK_COLORS.into_iter().enumerate() {
            controls.push((layout.color_box(i), action_color(color)));
        }
        controls.push((
            layout.color_box(QUICK_COLORS.len()),
            action_open(HUD_MENU_COLORS),
        ));
    }
    if state.tool != 0 {
        let y = layout.params_y();
        let x = layout.params_x();
        if layout.top_colors {
            let range = state_value_range(state);
            for (i, n) in state_presets(state).into_iter().enumerate() {
                if (range.min..=range.max).contains(&n) {
                    controls.push((layout.preset(i), action_u32(HUD_ACTION_PRESET, n)));
                }
            }
        }
        let shape_mode = is_effect_shape_mode(state);
        controls.extend([
            (
                HudRectF {
                    x: x + 48.0,
                    y,
                    width: 132.0,
                    height: 28.0,
                },
                action_simple(if shape_mode {
                    HUD_ACTION_STRENGTH
                } else {
                    HUD_ACTION_WIDTH
                }),
            ),
            (
                HudRectF {
                    x: x + 188.0,
                    y,
                    width: 48.0,
                    height: 28.0,
                },
                action_simple(if shape_mode {
                    HUD_ACTION_STRENGTH_NUMBER
                } else {
                    HUD_ACTION_NUMBER
                }),
            ),
        ]);
        if is_effect_brush(state) {
            let sy = layout.params_y() + if b.width < 464. { 84. } else { 42. };
            controls.push((
                HudRectF {
                    x: b.x + 65.0,
                    y: sy,
                    width: b.width - 140.0,
                    height: 28.0,
                },
                action_simple(HUD_ACTION_STRENGTH),
            ));
            controls.push((
                HudRectF {
                    x: b.x + b.width - 60.0,
                    y: sy,
                    width: 48.0,
                    height: 28.0,
                },
                action_simple(HUD_ACTION_STRENGTH_NUMBER),
            ));
        }
    }
    controls
}

fn menu_item_box(b: HudRectF, index: usize) -> HudRectF {
    HudRectF {
        x: b.x + 7.0,
        y: b.y + 7.0 + index as f32 * 36.0,
        width: b.width - 14.0,
        height: 36.0,
    }
}

fn effect_tab_box(b: HudRectF, blur: bool) -> HudRectF {
    let inner_w = (b.width - 14.0 - 4.0) * 0.5;
    HudRectF {
        x: b.x + 7.0 + if blur { inner_w + 4.0 } else { 0.0 },
        y: b.y + 7.0,
        width: inner_w,
        height: 32.0,
    }
}

fn effect_shape_box(b: HudRectF, index: usize) -> HudRectF {
    HudRectF {
        x: b.x + 7.0,
        y: b.y + 51.0 + index as f32 * 36.0,
        width: b.width - 14.0,
        height: 36.0,
    }
}

fn menu_box_impl(
    state: &HudStateC,
    screen: (u32, u32),
    selection: HudRectF,
    menu: u8,
) -> HudRectF {
    let layout = layout_spec(state, screen, selection);
    let toolbar = layout.bounds;
    let (anchor_x, anchor_y, width, height) = match menu {
        HUD_MENU_SHAPES => (layout.shapes_anchor, toolbar.y + 9.0, 160.0, 194.0),
        HUD_MENU_EFFECTS => (layout.effects_anchor, toolbar.y + 9.0, 176.0, 238.0),
        HUD_MENU_COLORS => {
            let anchor = layout.color_box(QUICK_COLORS.len());
            return color_paint::bounds(toolbar, anchor, screen, state.grid);
        }
        _ => return HudRectF::default(),
    };
    let y = if anchor_y >= height + 8.0 {
        anchor_y - height - 8.0
    } else {
        anchor_y + 44.0
    };
    HudRectF {
        x: snap(
            anchor_x.clamp(8.0, (screen.0 as f32 - width - 8.0).max(8.0)),
            state.grid,
        ),
        y: snap(
            y.clamp(8.0, (screen.1 as f32 - height - 8.0).max(8.0)),
            state.grid,
        ),
        width,
        height,
    }
}

fn hit_impl(
    state: &HudStateC,
    screen: (u32, u32),
    selection: HudRectF,
    p: (f64, f64),
) -> Option<HudActionC> {
    if !state.editing || state.picker_sampling {
        return None;
    }
    if state.menu != HUD_MENU_NONE {
        let menu = state.menu;
        let bounds = menu_box_impl(state, screen, selection, menu);
        if !bounds.contains(p) {
            if menu != HUD_MENU_COLORS
                || !layout_spec(state, screen, selection).bounds.contains(p)
            {
                return Some(action_simple(HUD_ACTION_DISMISS));
            }
        } else {
            if menu == HUD_MENU_COLORS {
                return Some(color_paint::hit(state, bounds, p));
            }
            if menu == HUD_MENU_EFFECTS {
                let shape = hud_effect_shape(state.effect);
                let is_blur = hud_effect_is_blur(state.effect);
                for blur in [false, true] {
                    if effect_tab_box(bounds, blur).contains(p) {
                        let packed = hud_effect_pack(blur, shape) | HUD_EFFECT_KEEP_MENU;
                        return Some(action_u32(HUD_ACTION_EFFECT, u32::from(packed)));
                    }
                }
                for (index, s) in [
                    HUD_EFFECT_SHAPE_BRUSH,
                    HUD_EFFECT_SHAPE_RECT,
                    HUD_EFFECT_SHAPE_SQUARE,
                    HUD_EFFECT_SHAPE_CIRCLE,
                    HUD_EFFECT_SHAPE_ELLIPSE,
                ]
                .into_iter()
                .enumerate()
                {
                    if effect_shape_box(bounds, index).contains(p) {
                        let packed = hud_effect_pack(is_blur, s);
                        return Some(action_u32(HUD_ACTION_EFFECT, u32::from(packed)));
                    }
                }
                return Some(action_simple(HUD_ACTION_BLANK));
            }
            let items: &[HudActionC] = &[
                action_u32(HUD_ACTION_SHAPE, 2),
                action_u32(HUD_ACTION_SHAPE, 14),
                action_u32(HUD_ACTION_SHAPE, 13),
                action_u32(HUD_ACTION_SHAPE, 4),
                action_u32(HUD_ACTION_SHAPE, 5),
            ];
            for (index, action) in items.iter().enumerate() {
                if menu_item_box(bounds, index).contains(p) {
                    return Some(*action);
                }
            }
            return Some(action_simple(HUD_ACTION_BLANK));
        }
    }
    let layout = layout_spec(state, screen, selection);
    if !layout.bounds.contains(p) {
        return None;
    }
    for (bounds, action) in controls_from(state, &layout) {
        if bounds.contains(p) {
            return Some(action);
        }
    }
    Some(action_simple(HUD_ACTION_BLANK))
}

fn slider_value_impl(
    state: &HudStateC,
    screen: (u32, u32),
    selection: HudRectF,
    p: (f64, f64),
    strength: bool,
) -> u32 {
    let layout = layout_spec(state, screen, selection);
    let b = layout.bounds;
    let range = if strength {
        state.blur_strength_range
    } else {
        state_value_range(state)
    };
    let (x, w) = if strength && !is_effect_shape_mode(state) {
        (b.x + 65.0, (b.width - 140.0).max(1.0))
    } else {
        (layout.params_x() + 48.0, 132.0)
    };
    let (min, max) = (range.min as f32, range.max as f32);
    let fraction = ((p.0 as f32 - x) / w).clamp(0.0, 1.0);
    if max <= min {
        range.min
    } else {
        ((min + fraction * (max - min)).round() as u32).clamp(range.min, range.max)
    }
}

fn tooltip_impl<'a>(
    state: &HudStateC,
    screen: (u32, u32),
    selection: HudRectF,
    fonts: Option<&HudFontApiC>,
) -> Option<(HudRectF, &'a str)> {
    if !state.editing
        || state.menu != HUD_MENU_NONE
        || state.picker_sampling
        || state.number_input_active != 0
    {
        return None;
    }
    let hovered = hit_impl(state, screen, selection, (state.pointer.x, state.pointer.y))?;
    let text = match (hovered.kind, hovered.subkind, hovered.u32_arg) {
        (HUD_ACTION_TOOL, _, 2) => "形状 (矩形/圆/线/箭头)",
        (HUD_ACTION_OPEN, HUD_MENU_SHAPES, _) => "切换形状",
        (HUD_ACTION_TOOL, _, 1) => "画笔",
        (HUD_ACTION_TOOL, _, 10) => "文字",
        (HUD_ACTION_TOOL, _, 11) => "递增序号",
        (HUD_ACTION_TOOL, _, 8) => "马赛克 / 模糊",
        (HUD_ACTION_OPEN, HUD_MENU_EFFECTS, _) => "切换效果",
        (HUD_ACTION_TOOL, _, 12) => "橡皮擦",
        (HUD_ACTION_TOOL, _, 7) => "荧光笔",
        (HUD_ACTION_UNDO, _, _) => "撤销 (Ctrl+Z)",
        (HUD_ACTION_REDO, _, _) => "重做 (Ctrl+Shift+Z)",
        (HUD_ACTION_OCR, _, _) => {
            if state.ocr_busy {
                "正在识别文字…"
            } else {
                "OCR 文字识别"
            }
        }
        (HUD_ACTION_LONGSHOT, _, _) => match state.trim_state {
            2 => "收起裁剪预览",
            1 => "显示裁剪预览",
            _ if state.longshot => "停止长截图",
            _ => "滚动长截图",
        },
        (HUD_ACTION_PIN, _, _) => "贴图到桌面",
        (HUD_ACTION_SAVE, _, _) => "保存 PNG (Ctrl+S)",
        (HUD_ACTION_COPY, _, _) => "复制到剪贴板 (Ctrl+C)",
        (HUD_ACTION_CANCEL, _, _) => "取消 (Esc)",
        (HUD_ACTION_GRIP, _, _) => "拖动工具栏",
        (HUD_ACTION_OPEN, HUD_MENU_COLORS, _) => "更多颜色",
        _ => return None,
    };
    let layout = layout_spec(state, screen, selection);
    let anchor = controls_from(state, &layout)
        .into_iter()
        .find(|(_, action)| *action == hovered)
        .map(|(boxf, _)| boxf)?;
    let text_w = font_measure(fonts, text, 11.5, f32::INFINITY);
    let width = (text_w + 18.0).ceil();
    let height = 26.0;
    let center_x = anchor.x + anchor.width * 0.5;
    let x = snap(
        (center_x - width * 0.5).clamp(8.0, (screen.0 as f32 - width - 8.0).max(8.0)),
        state.grid,
    );
    let above = layout.bounds.y - height - 8.0;
    let y = if above >= 8.0 {
        above
    } else {
        (layout.bounds.y + layout.bounds.height + 8.0)
            .min((screen.1 as f32 - height - 8.0).max(8.0))
    };
    Some((
        HudRectF {
            x,
            y: snap(y, state.grid),
            width,
            height,
        },
        text,
    ))
}

fn label_box_impl(
    s: HudRectF,
    text: &str,
    fonts: Option<&HudFontApiC>,
    grid: f32,
) -> HudRectF {
    let text_w = font_measure(fonts, text, 12.0, 420.0);
    let width = (text_w + 22.0).max(96.0).ceil();
    let y = if s.y >= 36.0 { s.y - 34.0 } else { s.y + 8.0 };
    HudRectF {
        x: snap(s.x.max(8.0), grid),
        y: snap(y.max(8.0), grid),
        width,
        height: 26.0,
    }
}

fn selection_label_box_impl(
    state: &HudStateC,
    s: HudRectF,
    text: &str,
    fonts: Option<&HudFontApiC>,
    screen: (u32, u32),
) -> HudRectF {
    let mut b = label_box_impl(s, text, fonts, state.grid);
    let w = screen.0 as f32;
    let h = screen.1 as f32;
    let clamp = |p: f32, limit: f32| snap(p, state.grid).clamp(8., limit.max(8.));
    b.x = clamp(b.x, w - b.width - 8.);
    let toolbar = state
        .editing
        .then(|| layout_spec(state, screen, s).bounds);
    let ys = [
        s.y - b.height - 8.,
        s.y + s.height + 8.,
        s.y + 8.,
        s.y + s.height - b.height - 8.,
    ];
    let y = ys.into_iter().find(|&y| {
        y >= 8.
            && y + b.height <= h - 8.
            && toolbar.is_none_or(|t| {
                b.x + b.width <= t.x
                    || b.x >= t.x + t.width
                    || y + b.height <= t.y
                    || y >= t.y + t.height
            })
    });
    b.y = clamp(y.unwrap_or(b.y), h - b.height - 8.);
    b
}

fn banner_box_impl(
    screen: (u32, u32),
    text: &str,
    fonts: Option<&HudFontApiC>,
    grid: f32,
) -> HudRectF {
    let text_w = font_measure(fonts, text, 12.5, 500.0);
    let width = (text_w + 46.0)
        .clamp(220.0, 560.0)
        .min((screen.0 as f32 - 16.0).max(160.0));
    HudRectF {
        x: snap(((screen.0 as f32 - width) * 0.5).max(8.0), grid),
        y: snap(20.0, grid),
        width,
        height: 40.0,
    }
}

fn error_box_impl(screen: (u32, u32), grid: f32) -> HudRectF {
    let width = 520.0_f32.min((screen.0 as f32 - 16.0).max(160.0));
    HudRectF {
        x: snap(((screen.0 as f32 - width) * 0.5).max(8.0), grid),
        y: snap(20.0, grid),
        width,
        height: 40.0,
    }
}

fn handle_boxes_impl(s: HudRectF) -> [HudRectF; 4] {
    let (right, bottom) = (s.x + s.width, s.y + s.height);
    [(s.x, s.y), (right, s.y), (right, bottom), (s.x, bottom)].map(|(x, y)| HudRectF {
        x: x - 4.5,
        y: y - 4.5,
        width: 9.0,
        height: 9.0,
    })
}

fn context_menu_size_impl(items: usize) -> HudSizeF {
    HudSizeF {
        width: CONTEXT_WIDTH,
        height: CONTEXT_PADDING * 2.0 + CONTEXT_ITEM * items as f32,
    }
}

fn context_item_box_impl(index: usize) -> HudRectF {
    HudRectF {
        x: CONTEXT_PADDING,
        y: CONTEXT_PADDING + CONTEXT_ITEM * index as f32,
        width: CONTEXT_WIDTH - CONTEXT_PADDING * 2.0,
        height: CONTEXT_ITEM,
    }
}

// ---------------------------------------------------------------------------
// 矢量光栅化与磨砂玻璃绘制器
// ---------------------------------------------------------------------------

enum IconShape {
    Path(&'static str, f32),
    Circle(f32, f32, f32, f32),
    Rect(f32, f32, f32, f32, f32, f32),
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
                IconShape::Path(data, width) => parse_path(data).map(|p| (p, width)),
                IconShape::Circle(x, y, r, width) => {
                    let mut b = PathBuilder::new();
                    b.push_circle(x, y, r);
                    b.finish().map(|p| (p, width))
                }
                IconShape::Rect(x, y, w, h, r, width) => rounded(
                    HudRectF {
                        x,
                        y,
                        width: w,
                        height: h,
                    },
                    r,
                )
                .map(|p| (p, width)),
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

pub(crate) fn rounded(b: HudRectF, r: f32) -> Option<Path> {
    if b.width <= 0.0 || b.height <= 0.0 {
        return None;
    }
    let r = r.min(b.width / 2.0).min(b.height / 2.0).max(0.0);
    let k = r * 0.552_284_8;
    let (x, y, right, bottom) = (b.x, b.y, b.x + b.width, b.y + b.height);
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(right - r, y);
    p.cubic_to(right - r + k, y, right, y + r - k, right, y + r);
    p.line_to(right, bottom - r);
    p.cubic_to(
        right,
        bottom - r + k,
        right - r + k,
        bottom,
        right - r,
        bottom,
    );
    p.line_to(x + r, bottom);
    p.cubic_to(x + r - k, bottom, x, bottom - r + k, x, bottom - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    p.close();
    p.finish()
}

pub(crate) fn paint(color: ColorValue) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(color[0], color[1], color[2], color[3]);
    p
}

pub(crate) fn font_measure(
    fonts: Option<&HudFontApiC>,
    text: &str,
    size: f32,
    wrap: f32,
) -> f32 {
    let Some(api) = fonts else {
        return 0.0;
    };
    (api.measure)(api.ctx, HudStrC::from_str(text), size, wrap).width
}

#[inline]
fn div255(v: u32) -> u32 {
    // Exact for all 0..=65025 (and safely covers 0..=65535).
    (v + 1 + (v >> 8)) >> 8
}

#[derive(Clone, PartialEq, Eq)]
struct GlassCacheKey {
    data_ptr: usize,
    data_len: usize,
    width: u32,
    height: u32,
    sample_hash: u64,
    bounds_bits: [u32; 4],
    sx_bits: u32,
    sy_bits: u32,
    clipped_sel: Option<(i32, i32, i32, i32)>,
    tint_top: ColorValue,
    tint_bottom: ColorValue,
}

#[derive(Default)]
struct GlassCache {
    entries: Vec<(GlassCacheKey, std::rc::Rc<Pixmap>)>,
    samples: Vec<[u32; 3]>,
    tmp: Vec<[u32; 3]>,
    col_sums: Vec<[u32; 3]>,
}

const GLASS_CACHE_MAX: usize = 8;

thread_local! {
    static GLASS_CACHE: core::cell::RefCell<GlassCache> =
        core::cell::RefCell::new(GlassCache::default());
}

fn backdrop_fingerprint(slice: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    if slice.is_empty() {
        return h;
    }
    let last = slice.len().saturating_sub(4);
    for off in [0, slice.len() / 3, slice.len() * 2 / 3, last] {
        let end = (off + 4).min(slice.len());
        for &b in &slice[off..end] {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

fn box_blur_rgb(
    buf: &mut [[u32; 3]],
    tmp: &mut [[u32; 3]],
    col_sums: &mut Vec<[u32; 3]>,
    w: usize,
    h: usize,
    radius: usize,
) {
    if w == 0 || h == 0 {
        return;
    }
    let window = (radius * 2 + 1) as u32;
    let recip = (1u32 << 20).div_ceil(window);
    for y in 0..h {
        let row = y * w;
        let mut sum = [0u32; 3];
        for dx in -(radius as isize)..=(radius as isize) {
            let sx = dx.clamp(0, w as isize - 1) as usize;
            let c = buf[row + sx];
            sum[0] += c[0];
            sum[1] += c[1];
            sum[2] += c[2];
        }
        for x in 0..w {
            tmp[row + x] = [
                (sum[0] * recip) >> 20,
                (sum[1] * recip) >> 20,
                (sum[2] * recip) >> 20,
            ];
            let remove = (x as isize - radius as isize).clamp(0, w as isize - 1) as usize;
            let add = (x as isize + radius as isize + 1).clamp(0, w as isize - 1) as usize;
            let cr = buf[row + remove];
            let ca = buf[row + add];
            sum[0] = sum[0] + ca[0] - cr[0];
            sum[1] = sum[1] + ca[1] - cr[1];
            sum[2] = sum[2] + ca[2] - cr[2];
        }
    }
    // Row-major vertical pass for sequential cache-friendly memory access.
    col_sums.clear();
    col_sums.resize(w, [0u32; 3]);
    let max_y = h as isize - 1;
    for dy in -(radius as isize)..=(radius as isize) {
        let sy = dy.clamp(0, max_y) as usize;
        let src = &tmp[sy * w..(sy + 1) * w];
        for (sum, c) in col_sums.iter_mut().zip(src.iter()) {
            sum[0] += c[0];
            sum[1] += c[1];
            sum[2] += c[2];
        }
    }
    for y in 0..h {
        let dst = &mut buf[y * w..(y + 1) * w];
        for (px, sum) in dst.iter_mut().zip(col_sums.iter()) {
            *px = [
                (sum[0] * recip) >> 20,
                (sum[1] * recip) >> 20,
                (sum[2] * recip) >> 20,
            ];
        }
        if y + 1 < h {
            let remove_y = (y as isize - radius as isize).clamp(0, max_y) as usize;
            let add_y = (y as isize + radius as isize + 1).clamp(0, max_y) as usize;
            let rem_row = &tmp[remove_y * w..(remove_y + 1) * w];
            let add_row = &tmp[add_y * w..(add_y + 1) * w];
            for ((sum, ca), cr) in col_sums.iter_mut().zip(add_row.iter()).zip(rem_row.iter()) {
                sum[0] = sum[0] + ca[0] - cr[0];
                sum[1] = sum[1] + ca[1] - cr[1];
                sum[2] = sum[2] + ca[2] - cr[2];
            }
        }
    }
}

pub(crate) struct Painter<'a> {
    pub(crate) pm: PixmapMut<'a>,
    pub(crate) transform: Transform,
}

struct GlyphFillCtx<'a, 'b> {
    painter: &'a mut Painter<'b>,
    paint: Paint<'static>,
}

extern "C" fn glyph_sink(user_data: *mut c_void, verbs: *const HudPathVerbC, len: usize) {
    if user_data.is_null() || verbs.is_null() || len == 0 {
        return;
    }
    let ctx = unsafe { &mut *(user_data as *mut GlyphFillCtx<'_, '_>) };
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
        ctx.painter.fill(&path, &ctx.paint);
    }
}

impl Painter<'_> {
    pub(crate) fn fill(&mut self, path: &Path, p: &Paint<'_>) {
        self.pm
            .fill_path(path, p, FillRule::Winding, self.transform, None);
    }

    pub(crate) fn rect(&mut self, b: HudRectF, r: f32, color: ColorValue) {
        if let Some(path) = rounded(b, r) {
            self.fill(&path, &paint(color));
        }
    }

    pub(crate) fn border(&mut self, b: HudRectF, r: f32, color: ColorValue, width: f32) {
        if let Some(path) = rounded(b, r) {
            let stroke = Stroke {
                width,
                ..Stroke::default()
            };
            self.pm
                .stroke_path(&path, &paint(color), &stroke, self.transform, None);
        }
    }

    fn menu_row(
        &mut self,
        r: HudRectF,
        pal: &UiPalette,
        selected: bool,
        hovered: bool,
        dark: bool,
    ) {
        // 深色选中行使用浅色文字，指针经过时保留选中底色与描边。
        if selected && (dark || !hovered) {
            self.gradient(r, 9.0, &[pal.menu_selected_top, pal.menu_selected_bottom]);
            self.border(r.inset(0.5), 8.5, pal.menu_selected_border, 0.8);
        } else if hovered {
            self.rect(r, 9.0, pal.menu_item_hover);
        }
    }

    fn gradient_border(&mut self, b: HudRectF, r: f32, colors: &[ColorValue], width: f32) {
        let Some(path) = rounded(b, r) else {
            return;
        };
        let Some(shader) = LinearGradient::new(
            Point::from_xy(b.x, b.y),
            Point::from_xy(b.x, b.y + b.height),
            colors
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    GradientStop::new(
                        i as f32 / (colors.len() - 1).max(1) as f32,
                        Color::from_rgba8(c[0], c[1], c[2], c[3]),
                    )
                })
                .collect(),
            SpreadMode::Pad,
            Transform::identity(),
        ) else {
            return;
        };
        self.pm.stroke_path(
            &path,
            &Paint {
                shader,
                ..Paint::default()
            },
            &Stroke {
                width,
                ..Stroke::default()
            },
            self.transform,
            None,
        );
    }

    fn gradient(&mut self, b: HudRectF, r: f32, colors: &[ColorValue]) {
        let Some(path) = rounded(b, r) else {
            return;
        };
        let Some(shader) = LinearGradient::new(
            Point::from_xy(b.x, b.y),
            Point::from_xy(b.x + b.width, b.y + b.height),
            colors
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    GradientStop::new(
                        i as f32 / (colors.len() - 1) as f32,
                        Color::from_rgba8(c[0], c[1], c[2], c[3]),
                    )
                })
                .collect(),
            SpreadMode::Pad,
            Transform::identity(),
        ) else {
            return;
        };
        self.fill(
            &path,
            &Paint {
                shader,
                ..Paint::default()
            },
        );
    }

    pub(crate) fn line(&mut self, a: (f32, f32), b: (f32, f32), color: ColorValue, width: f32) {
        let mut p = PathBuilder::new();
        p.move_to(a.0, a.1);
        p.line_to(b.0, b.1);
        if let Some(path) = p.finish() {
            self.pm.stroke_path(
                &path,
                &paint(color),
                &Stroke {
                    width,
                    line_cap: LineCap::Round,
                    ..Stroke::default()
                },
                self.transform,
                None,
            );
        }
    }

    pub(crate) fn text(
        &mut self,
        fonts: Option<&HudFontApiC>,
        value: &str,
        x: f32,
        y: f32,
        size: f32,
        color: ColorValue,
    ) {
        let Some(api) = fonts else {
            return;
        };
        let mut fill_ctx = GlyphFillCtx {
            painter: self,
            paint: paint(color),
        };
        (api.outline)(
            api.ctx,
            HudStrC::from_str(value),
            x,
            y,
            size,
            1000.0,
            glyph_sink,
            &mut fill_ctx as *mut _ as *mut c_void,
        );
    }

    pub(crate) fn icon(&mut self, name: &str, b: HudRectF, color: ColorValue) {
        static ICONS: OnceLock<Vec<Icon>> = OnceLock::new();
        let Some(icon) = ICONS
            .get_or_init(icons::definitions)
            .iter()
            .find(|icon| icon.name == name)
        else {
            return;
        };
        let local = Transform::from_scale(b.width / 24.0, b.height / 24.0)
            .post_translate(b.x, b.y)
            .post_concat(self.transform);
        for (path, width) in &icon.paths {
            if *width > 0.0 {
                self.pm.stroke_path(
                    path,
                    &paint(color),
                    &Stroke {
                        width: *width,
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    },
                    local,
                    None,
                );
            } else {
                self.pm
                    .fill_path(path, &paint(color), FillRule::Winding, local, None);
            }
        }
    }

    fn shadow(&mut self, b: HudRectF, r: f32) {
        for i in (1..=10).rev() {
            let spread = i as f32 * 0.95;
            let alpha = ((11 - i) / 2 + 2) as u8;
            self.rect(
                HudRectF {
                    x: b.x - spread,
                    y: b.y + 3.0 - spread * 0.6,
                    width: b.width + spread * 2.0,
                    height: b.height + spread * 2.0,
                },
                r + spread,
                [0, 0, 0, alpha],
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn panel_glass(
        &mut self,
        b: HudRectF,
        r: f32,
        backdrop: Option<&HudBackdropC>,
        tint_top: ColorValue,
        tint_bottom: ColorValue,
        outer_border: ColorValue,
        inner_top: ColorValue,
        inner_bottom: ColorValue,
    ) {
        self.shadow(b, r);
        let filled = match backdrop {
            Some(bg) => self.fill_frosted_backdrop(b, r, bg, tint_top, tint_bottom),
            None => false,
        };
        if !filled {
            self.gradient(b, r, &[tint_top, tint_bottom]);
        }
        self.border(b, r, outer_border, 0.9);
        self.gradient_border(
            b.inset(0.6),
            (r - 0.6).max(0.0),
            &[inner_top, inner_bottom],
            1.0,
        );
    }

    fn fill_frosted_backdrop(
        &mut self,
        b: HudRectF,
        r: f32,
        backdrop: &HudBackdropC,
        tint_top: ColorValue,
        tint_bottom: ColorValue,
    ) -> bool {
        if backdrop.kind != HUD_BACKDROP_SHM_BGRA && backdrop.kind != HUD_BACKDROP_LIVE_FRAME {
            return false;
        }
        let Some(path) = rounded(b, r) else {
            return false;
        };
        let sx = self.transform.sx.max(0.1);
        let sy = self.transform.sy.max(0.1);
        let ds = if sx >= 1.75 { 3.0 } else { 2.0 };
        let gw = (b.width * sx / ds).ceil().clamp(4.0, 480.0) as usize;
        let gh = (b.height * sy / ds).ceil().clamp(4.0, 260.0) as usize;
        let pad = 8usize;
        let sw = gw + pad * 2;
        let sh = gh + pad * 2;

        let cache_key = if backdrop.kind == HUD_BACKDROP_SHM_BGRA {
            if backdrop.data.is_null() || backdrop.width == 0 || backdrop.height == 0 {
                return false;
            }
            let slice = unsafe { core::slice::from_raw_parts(backdrop.data, backdrop.len) };
            let (pw, ph) = (backdrop.width as i32, backdrop.height as i32);
            let (lw, lh) = (
                backdrop.logical_w.max(1) as f32,
                backdrop.logical_h.max(1) as f32,
            );
            let scale_x = backdrop.physical_w as f32 / lw;
            let scale_y = backdrop.physical_h as f32 / lh;
            let px0 = (((b.x + (-(pad as f32) + 0.5) / gw as f32 * b.width) * scale_x).round()
                as i32)
                .clamp(0, pw - 1);
            let py0 = (((b.y + (-(pad as f32) + 0.5) / gh as f32 * b.height) * scale_y).round()
                as i32)
                .clamp(0, ph - 1);
            let px1 = (((b.x + ((sw - 1) as f32 - pad as f32 + 0.5) / gw as f32 * b.width)
                * scale_x)
                .round() as i32)
                .clamp(0, pw - 1)
                + 1;
            let py1 = (((b.y + ((sh - 1) as f32 - pad as f32 + 0.5) / gh as f32 * b.height)
                * scale_y)
                .round() as i32)
                .clamp(0, ph - 1)
                + 1;
            let sel_right = backdrop.sel_x.saturating_add_unsigned(backdrop.sel_w);
            let sel_bottom = backdrop.sel_y.saturating_add_unsigned(backdrop.sel_h);
            let ix0 = backdrop.sel_x.max(px0);
            let iy0 = backdrop.sel_y.max(py0);
            let ix1 = sel_right.min(px1);
            let iy1 = sel_bottom.min(py1);
            let clipped_sel = (ix0 < ix1 && iy0 < iy1).then_some((ix0, iy0, ix1, iy1));
            Some(GlassCacheKey {
                data_ptr: backdrop.data as usize,
                data_len: backdrop.len,
                width: backdrop.width,
                height: backdrop.height,
                sample_hash: backdrop_fingerprint(slice),
                bounds_bits: [
                    b.x.to_bits(),
                    b.y.to_bits(),
                    b.width.to_bits(),
                    b.height.to_bits(),
                ],
                sx_bits: sx.to_bits(),
                sy_bits: sy.to_bits(),
                clipped_sel,
                tint_top,
                tint_bottom,
            })
        } else {
            None
        };

        let glass = GLASS_CACHE.with(|cell| -> Option<std::rc::Rc<Pixmap>> {
            let mut cache = cell.borrow_mut();
            if let Some(key) = &cache_key
                && let Some(pos) = cache.entries.iter().position(|(k, _)| k == key)
            {
                let entry = cache.entries.remove(pos);
                let pm = std::rc::Rc::clone(&entry.1);
                cache.entries.push(entry);
                return Some(pm);
            }

            let count = sw * sh;
            cache.samples.resize(count, [0u32; 3]);
            cache.tmp.resize(count, [0u32; 3]);
            let GlassCache {
                samples,
                tmp,
                col_sums,
                entries,
            } = &mut *cache;

            if backdrop.kind == HUD_BACKDROP_SHM_BGRA {
                let slice = unsafe { core::slice::from_raw_parts(backdrop.data, backdrop.len) };
                let (pw, ph) = (backdrop.width as i32, backdrop.height as i32);
                let stride = backdrop.stride as usize;
                let (lw, lh) = (
                    backdrop.logical_w.max(1) as f32,
                    backdrop.logical_h.max(1) as f32,
                );
                let scale_x = backdrop.physical_w as f32 / lw;
                let scale_y = backdrop.physical_h as f32 / lh;
                let sel_right = backdrop.sel_x.saturating_add_unsigned(backdrop.sel_w);
                let sel_bottom = backdrop.sel_y.saturating_add_unsigned(backdrop.sel_h);
                for gy in 0..sh {
                    let ly = b.y + (gy as f32 - pad as f32 + 0.5) / gh as f32 * b.height;
                    let py = ((ly * scale_y).round() as i32).clamp(0, ph - 1);
                    let outside_y = py < backdrop.sel_y || py >= sel_bottom;
                    let row_off = py as usize * stride;
                    let dst_row = &mut samples[gy * sw..(gy + 1) * sw];
                    for (gx, dst) in dst_row.iter_mut().enumerate() {
                        let lx = b.x + (gx as f32 - pad as f32 + 0.5) / gw as f32 * b.width;
                        let px = ((lx * scale_x).round() as i32).clamp(0, pw - 1);
                        let off = row_off + px as usize * 4;
                        let rgb = if off + 4 <= slice.len() {
                            [slice[off + 2], slice[off + 1], slice[off]]
                        } else {
                            [0, 0, 0]
                        };
                        let outside = outside_y || px < backdrop.sel_x || px >= sel_right;
                        *dst = if outside {
                            [
                                div255(u32::from(rgb[0]) * 102),
                                div255(u32::from(rgb[1]) * 102),
                                div255(u32::from(rgb[2]) * 102),
                            ]
                        } else {
                            [u32::from(rgb[0]), u32::from(rgb[1]), u32::from(rgb[2])]
                        };
                    }
                }
            } else {
                let (pm_w, pm_h) = (self.pm.width() as i32, self.pm.height() as i32);
                let data = self.pm.data_mut();
                for gy in 0..sh {
                    let ly = b.y + (gy as f32 - pad as f32 + 0.5) / gh as f32 * b.height;
                    let py = ((ly * sy + self.transform.ty).round() as i32).clamp(0, pm_h - 1);
                    let row_off = py as usize * pm_w as usize * 4;
                    let dst_row = &mut samples[gy * sw..(gy + 1) * sw];
                    for (gx, dst) in dst_row.iter_mut().enumerate() {
                        let lx = b.x + (gx as f32 - pad as f32 + 0.5) / gw as f32 * b.width;
                        let px = ((lx * sx + self.transform.tx).round() as i32).clamp(0, pm_w - 1);
                        let idx = row_off + px as usize * 4;
                        *dst = [
                            u32::from(data[idx]),
                            u32::from(data[idx + 1]),
                            u32::from(data[idx + 2]),
                        ];
                    }
                }
            }

            for _ in 0..3 {
                box_blur_rgb(&mut samples[..count], &mut tmp[..count], col_sums, sw, sh, 5);
            }

            let mut glass = Pixmap::new(gw as u32, gh as u32)?;
            let out = glass.data_mut();
            let denom = (gh.saturating_sub(1)).max(1) as i32;
            for y in 0..gh {
                let t = y as i32;
                let tr = tint_top[0] as i32
                    + ((tint_bottom[0] as i32 - tint_top[0] as i32) * t) / denom;
                let tg = tint_top[1] as i32
                    + ((tint_bottom[1] as i32 - tint_top[1] as i32) * t) / denom;
                let tb = tint_top[2] as i32
                    + ((tint_bottom[2] as i32 - tint_top[2] as i32) * t) / denom;
                let ta = tint_top[3] as i32
                    + ((tint_bottom[3] as i32 - tint_top[3] as i32) * t) / denom;
                let inv_a = 255 - ta;
                let src_row = &samples[(y + pad) * sw + pad..(y + pad) * sw + pad + gw];
                let dst_row = &mut out[y * gw * 4..(y + 1) * gw * 4];
                for (x, c) in src_row.iter().enumerate() {
                    let (r, g, bl) = (c[0] as i32, c[1] as i32, c[2] as i32);
                    let luma = (77 * r + 150 * g + 29 * bl) >> 8;
                    let vr = (luma + ((r - luma) * 124) / 100).clamp(0, 255);
                    let vg = (luma + ((g - luma) * 124) / 100).clamp(0, 255);
                    let vb = (luma + ((bl - luma) * 124) / 100).clamp(0, 255);
                    let h = ((x as u32).wrapping_mul(0x9E37_79B9)
                        ^ (y as u32).wrapping_mul(0x85EB_CA6B))
                    .rotate_left(13)
                    .wrapping_mul(0xC2B2_AE35);
                    let dither = ((h >> 28) % 3) as i32 - 1;
                    let idx = x * 4;
                    dst_row[idx] =
                        (div255((vr * inv_a + tr * ta) as u32) as i32 + dither).clamp(0, 255) as u8;
                    dst_row[idx + 1] =
                        (div255((vg * inv_a + tg * ta) as u32) as i32 + dither).clamp(0, 255) as u8;
                    dst_row[idx + 2] =
                        (div255((vb * inv_a + tb * ta) as u32) as i32 + dither).clamp(0, 255) as u8;
                    dst_row[idx + 3] = 255;
                }
            }

            let rc = std::rc::Rc::new(glass);
            if let Some(key) = cache_key {
                if entries.len() >= GLASS_CACHE_MAX {
                    entries.remove(0);
                }
                entries.push((key, std::rc::Rc::clone(&rc)));
            }
            Some(rc)
        });

        let Some(glass) = glass else {
            return false;
        };

        let pattern = Pattern::new(
            (*glass).as_ref(),
            SpreadMode::Pad,
            FilterQuality::Bilinear,
            1.0,
            Transform::from_scale(b.width / gw as f32, b.height / gh as f32)
                .post_translate(b.x, b.y),
        );
        self.fill(
            &path,
            &Paint {
                shader: pattern,
                anti_alias: true,
                ..Paint::default()
            },
        );
        true
    }

    fn panel(&mut self, b: HudRectF, r: f32, backdrop: Option<&HudBackdropC>, pal: &UiPalette) {
        self.panel_glass(
            b,
            r,
            backdrop,
            pal.panel_top,
            pal.panel_bottom,
            pal.panel_outer_border,
            pal.panel_inner_top,
            pal.panel_inner_bottom,
        );
    }
}

unsafe fn painter_from_canvas<'a>(canvas: *mut HudCanvasC) -> Option<Painter<'a>> {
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

fn draw_slider(p: &mut Painter<'_>, b: HudRectF, value: f32, min: f32, max: f32, pal: &UiPalette) {
    let fraction = if max <= min {
        0.5
    } else {
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    };
    let y = b.y + 14.0;
    let x = b.x + fraction * b.width;
    p.line((b.x, y), (b.x + b.width, y), pal.slider_track, 3.5);
    p.line((b.x, y), (x, y), pal.slider_active, 3.5);
    let knob = HudRectF {
        x: x - 6.5,
        y: y - 6.5,
        width: 13.0,
        height: 13.0,
    };
    p.rect(knob, 6.5, WHITE);
    p.border(knob, 6.5, pal.slider_knob_border, 1.2);
}

fn draw_number(
    p: &mut Painter<'_>,
    fonts: Option<&HudFontApiC>,
    b: HudRectF,
    value: &str,
    focused: bool,
    pal: &UiPalette,
) {
    p.rect(b, 8.0, pal.input_bg);
    p.border(
        b.inset(0.5),
        8.0,
        if focused {
            pal.input_focus_border
        } else {
            pal.input_border
        },
        1.0,
    );
    let text_w = font_measure(fonts, value, 12.0, b.width);
    let tx = b.x + ((b.width - text_w) * 0.5).max(4.0);
    p.text(fonts, value, tx, b.y + 6.5, 12.0, pal.input_text);
}

// ---------------------------------------------------------------------------
// C-ABI 虚表导出函数
// ---------------------------------------------------------------------------

extern "C" fn v1_shadow_margin() -> f32 {
    SHADOW_MARGIN
}

extern "C" fn v1_needs_backdrop() -> bool {
    true
}

extern "C" fn v1_selection_border(dark: bool) -> HudRgba {
    HudRgba::from_array(selection_border_rgba(dark))
}

extern "C" fn v1_handle_boxes(selection: HudRectF, out_four: *mut HudRectF) {
    if out_four.is_null() {
        return;
    }
    let boxes = handle_boxes_impl(selection);
    for (i, b) in boxes.into_iter().enumerate() {
        unsafe { *out_four.add(i) = b };
    }
}

extern "C" fn v1_toolbar_bounds(
    state: *const HudStateC,
    screen: HudSizeU,
    selection: HudRectF,
) -> HudRectF {
    let Some(state) = (unsafe { state.as_ref() }) else {
        return HudRectF::default();
    };
    layout_spec(state, (screen.width, screen.height), selection).bounds
}

extern "C" fn v1_menu_bounds(
    state: *const HudStateC,
    screen: HudSizeU,
    selection: HudRectF,
    menu: u8,
) -> HudRectF {
    let Some(state) = (unsafe { state.as_ref() }) else {
        return HudRectF::default();
    };
    menu_box_impl(state, (screen.width, screen.height), selection, menu)
}

extern "C" fn v1_hit_test(
    state: *const HudStateC,
    screen: HudSizeU,
    selection: HudRectF,
    point: HudPointD,
    out_action: *mut HudActionC,
) -> bool {
    let Some(state) = (unsafe { state.as_ref() }) else {
        return false;
    };
    match hit_impl(
        state,
        (screen.width, screen.height),
        selection,
        (point.x, point.y),
    ) {
        Some(act) => {
            if !out_action.is_null() {
                unsafe { *out_action = act };
            }
            true
        }
        None => false,
    }
}

extern "C" fn v1_slider_value(
    state: *const HudStateC,
    screen: HudSizeU,
    selection: HudRectF,
    point: HudPointD,
    strength: bool,
) -> u32 {
    let Some(state) = (unsafe { state.as_ref() }) else {
        return 0;
    };
    slider_value_impl(
        state,
        (screen.width, screen.height),
        selection,
        (point.x, point.y),
        strength,
    )
}

extern "C" fn v1_adjust_color(
    state: *const HudStateC,
    menu_bounds: HudRectF,
    track: u8,
    point: HudPointD,
    out_hsv: *mut HudHsv,
    out_color: *mut HudRgba,
) {
    let Some(state) = (unsafe { state.as_ref() }) else {
        return;
    };
    let (hsv, color) = color_paint::adjust_color(state, menu_bounds, track, (point.x, point.y));
    if !out_hsv.is_null() {
        unsafe { *out_hsv = hsv };
    }
    if !out_color.is_null() {
        unsafe { *out_color = color };
    }
}

extern "C" fn v1_tooltip_query(
    state: *const HudStateC,
    screen: HudSizeU,
    selection: HudRectF,
    fonts: *const HudFontApiC,
    out_bounds: *mut HudRectF,
    out_text_buf: *mut u8,
    out_text_cap: usize,
    out_text_len: *mut usize,
) -> bool {
    let Some(state) = (unsafe { state.as_ref() }) else {
        return false;
    };
    let fonts_ref = unsafe { fonts.as_ref() };
    let Some((bounds, text)) =
        tooltip_impl(state, (screen.width, screen.height), selection, fonts_ref)
    else {
        return false;
    };
    if !out_bounds.is_null() {
        unsafe { *out_bounds = bounds };
    }
    let bytes = text.as_bytes();
    let copy_len = bytes.len().min(out_text_cap);
    if !out_text_buf.is_null() && copy_len > 0 {
        unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), out_text_buf, copy_len) };
    }
    if !out_text_len.is_null() {
        unsafe { *out_text_len = copy_len };
    }
    true
}

extern "C" fn v1_label_box(
    selection: HudRectF,
    text: HudStrC,
    fonts: *const HudFontApiC,
    grid: f32,
) -> HudRectF {
    let s = unsafe { text.as_str() };
    label_box_impl(selection, s, unsafe { fonts.as_ref() }, grid)
}

extern "C" fn v1_selection_label_box(
    state: *const HudStateC,
    selection: HudRectF,
    text: HudStrC,
    fonts: *const HudFontApiC,
    screen: HudSizeU,
) -> HudRectF {
    let s = unsafe { text.as_str() };
    let fonts_ref = unsafe { fonts.as_ref() };
    let Some(state) = (unsafe { state.as_ref() }) else {
        return label_box_impl(selection, s, fonts_ref, 1.0);
    };
    selection_label_box_impl(
        state,
        selection,
        s,
        fonts_ref,
        (screen.width, screen.height),
    )
}

extern "C" fn v1_banner_box(
    screen: HudSizeU,
    text: HudStrC,
    fonts: *const HudFontApiC,
    grid: f32,
) -> HudRectF {
    let s = unsafe { text.as_str() };
    banner_box_impl(
        (screen.width, screen.height),
        s,
        unsafe { fonts.as_ref() },
        grid,
    )
}

extern "C" fn v1_error_box(screen: HudSizeU, grid: f32) -> HudRectF {
    error_box_impl((screen.width, screen.height), grid)
}

extern "C" fn v1_context_menu_size(items: usize) -> HudSizeF {
    context_menu_size_impl(items)
}

extern "C" fn v1_context_item_box(index: usize) -> HudRectF {
    context_item_box_impl(index)
}

extern "C" fn v1_context_hit(items: usize, point: HudPointD) -> usize {
    (0..items)
        .find(|&i| context_item_box_impl(i).contains((point.x, point.y)))
        .unwrap_or(usize::MAX)
}

extern "C" fn v1_draw_panel(
    canvas: *mut HudCanvasC,
    bounds: HudRectF,
    radius: f32,
    dark: bool,
    backdrop: *const HudBackdropC,
) -> bool {
    let Some(mut p) = (unsafe { painter_from_canvas(canvas) }) else {
        return false;
    };
    let pal = UiPalette::for_mode(dark);
    p.panel(bounds, radius, unsafe { backdrop.as_ref() }, &pal);
    true
}

extern "C" fn v1_draw_handle(canvas: *mut HudCanvasC, b: HudRectF, dark: bool) -> bool {
    let Some(mut p) = (unsafe { painter_from_canvas(canvas) }) else {
        return false;
    };
    let rim = selection_border_rgba(dark);
    p.rect(
        HudRectF {
            x: b.x - 0.8,
            y: b.y + 0.4,
            width: b.width + 1.6,
            height: b.height + 1.6,
        },
        2.8,
        [0, 0, 0, 56],
    );
    p.rect(b, 2.2, WHITE);
    p.border(b.inset(0.5), 2.0, rim, 1.45);
    true
}

extern "C" fn v1_draw_label(
    canvas: *mut HudCanvasC,
    b: HudRectF,
    text: HudStrC,
    fonts: *const HudFontApiC,
    backdrop: *const HudBackdropC,
    dark: bool,
    snapped: bool,
) -> bool {
    let Some(mut p) = (unsafe { painter_from_canvas(canvas) }) else {
        return false;
    };
    let pal = UiPalette::for_mode(dark);
    let fonts_ref = unsafe { fonts.as_ref() };
    let text = unsafe { text.as_str() };
    if snapped {
        p.shadow(b, 8.0);
        p.gradient(b, 8.0, &[pal.snapped_top, pal.snapped_bottom]);
        p.border(b.inset(0.4), 7.6, pal.snapped_border, 0.95);
        p.text(
            fonts_ref,
            text,
            b.x + 11.0,
            b.y + 5.5,
            12.0,
            pal.snapped_text,
        );
    } else {
        p.panel(b, 8.0, unsafe { backdrop.as_ref() }, &pal);
        p.text(fonts_ref, text, b.x + 11.0, b.y + 5.5, 12.0, pal.ink);
    }
    true
}

extern "C" fn v1_draw_notice(
    canvas: *mut HudCanvasC,
    b: HudRectF,
    message: HudStrC,
    kind: u8,
    fonts: *const HudFontApiC,
    backdrop: *const HudBackdropC,
    dark: bool,
) -> bool {
    let Some(mut p) = (unsafe { painter_from_canvas(canvas) }) else {
        return false;
    };
    let pal = UiPalette::for_mode(dark);
    let (top, bottom, dot) = match (dark, kind) {
        (true, HUD_NOTICE_ERROR) => ([74, 48, 41, 236], [52, 34, 31, 242], pal.danger_text),
        (true, HUD_NOTICE_SUCCESS) => ([30, 56, 45, 236], [22, 42, 35, 242], [142, 204, 171, 255]),
        (true, _) => ([35, 54, 74, 236], [26, 41, 56, 242], pal.slider_active),
        (false, HUD_NOTICE_ERROR) => (
            [254, 234, 241, 240],
            [250, 218, 230, 244],
            [212, 72, 120, 255],
        ),
        (false, HUD_NOTICE_SUCCESS) => (
            [224, 250, 236, 240],
            [206, 242, 222, 244],
            [38, 148, 96, 255],
        ),
        (false, _) => (
            [234, 244, 255, 240],
            [218, 234, 252, 244],
            [48, 132, 224, 255],
        ),
    };
    p.panel_glass(
        b,
        14.0,
        unsafe { backdrop.as_ref() },
        top,
        bottom,
        pal.panel_outer_border,
        pal.panel_inner_top,
        pal.panel_inner_bottom,
    );
    p.rect(
        HudRectF {
            x: b.x + 14.0,
            y: b.y + (b.height - 8.0) * 0.5,
            width: 8.0,
            height: 8.0,
        },
        4.0,
        dot,
    );
    p.text(
        unsafe { fonts.as_ref() },
        unsafe { message.as_str() },
        b.x + 30.0,
        b.y + 11.5,
        12.5,
        pal.ink,
    );
    true
}

extern "C" fn v1_draw_tooltip(
    canvas: *mut HudCanvasC,
    b: HudRectF,
    label: HudStrC,
    fonts: *const HudFontApiC,
    backdrop: *const HudBackdropC,
    dark: bool,
) -> bool {
    let Some(mut p) = (unsafe { painter_from_canvas(canvas) }) else {
        return false;
    };
    let pal = UiPalette::for_mode(dark);
    p.panel(b, 9.0, unsafe { backdrop.as_ref() }, &pal);
    p.text(
        unsafe { fonts.as_ref() },
        unsafe { label.as_str() },
        b.x + 9.0,
        b.y + 5.5,
        11.5,
        pal.ink,
    );
    true
}

extern "C" fn v1_draw_context_menu(
    canvas: *mut HudCanvasC,
    origin: HudPointF,
    items_ptr: *const HudStrC,
    items_len: usize,
    hover_index: usize,
    danger_index: usize,
    fonts: *const HudFontApiC,
    dark: bool,
) -> bool {
    let Some(mut p) = (unsafe { painter_from_canvas(canvas) }) else {
        return false;
    };
    let items = if items_len == 0 || items_ptr.is_null() {
        &[][..]
    } else {
        unsafe { core::slice::from_raw_parts(items_ptr, items_len) }
    };
    let pal = UiPalette::for_mode(dark);
    let fonts_ref = unsafe { fonts.as_ref() };
    let size = context_menu_size_impl(items.len());
    p.panel(
        HudRectF {
            x: origin.x,
            y: origin.y,
            width: size.width,
            height: size.height,
        },
        14.0,
        None,
        &pal,
    );
    for (i, label) in items.iter().enumerate() {
        let item_box = context_item_box_impl(i);
        let b = HudRectF {
            x: item_box.x + origin.x,
            y: item_box.y + origin.y,
            ..item_box
        };
        if hover_index == i {
            p.rect(b, 8.0, pal.menu_item_hover);
        }
        let color = if danger_index == i {
            pal.danger_text
        } else {
            pal.ink
        };
        p.text(
            fonts_ref,
            unsafe { label.as_str() },
            b.x + 12.0,
            b.y + 8.5,
            13.0,
            color,
        );
    }
    true
}

extern "C" fn v1_draw_toolbar(
    canvas: *mut HudCanvasC,
    logical: HudSizeU,
    s: HudRectF,
    state: *const HudStateC,
    fonts: *const HudFontApiC,
    backdrop: *const HudBackdropC,
) -> bool {
    let Some(state) = (unsafe { state.as_ref() }) else {
        return false;
    };
    let Some(mut p) = (unsafe { painter_from_canvas(canvas) }) else {
        return false;
    };
    let fonts_ref = unsafe { fonts.as_ref() };
    let pal = UiPalette::for_mode(state.dark);
    let screen = (logical.width, logical.height);
    let layout = layout_spec(state, screen, s);
    let b = layout.bounds;
    p.panel(b, 19., unsafe { backdrop.as_ref() }, &pal);
    let hovered = hit_impl(state, screen, s, (state.pointer.x, state.pointer.y));

    if hovered == Some(action_simple(HUD_ACTION_GRIP)) {
        p.rect(layout.grip, 11.0, pal.hover_bg);
    }
    p.icon(
        "grip",
        HudRectF {
            x: layout.grip.x + 3.0,
            y: layout.grip.y + 7.0,
            width: 16.0,
            height: 20.0,
        },
        if hovered == Some(action_simple(HUD_ACTION_GRIP)) {
            pal.hover_muted
        } else {
            pal.muted
        },
    );

    let pressed = (state.pressed.kind != HUD_ACTION_NONE).then_some(state.pressed);
    for slot in &layout.buttons {
        let selected = match (slot.action.kind, slot.action.u32_arg) {
            (HUD_ACTION_TOOL, 2) => matches!(state.tool, 2 | 4 | 5 | 13 | 14),
            (HUD_ACTION_TOOL, t) => u32::from(state.tool) == t,
            (HUD_ACTION_LONGSHOT, _) => state.longshot || state.trim_state == 2,
            (HUD_ACTION_OCR, _) => state.ocr_busy,
            _ => false,
        };
        let split_rect = match slot.chevron {
            Some((chev, _)) => HudRectF {
                x: slot.rect.x,
                y: slot.rect.y,
                width: slot.rect.width + chev.width,
                height: slot.rect.height,
            },
            None => slot.rect,
        };
        let split_hovered = hovered == Some(slot.action)
            || slot
                .chevron
                .is_some_and(|(_, menu)| hovered == Some(action_open(menu)));
        let pill_r: f32 = 10.;

        if selected {
            let (top, bottom, border) = if slot.action.kind == HUD_ACTION_LONGSHOT && state.longshot
            {
                (pal.longshot_top, pal.longshot_bottom, pal.longshot_border)
            } else {
                (pal.tool_bg, pal.tool_bg, pal.tool_border)
            };
            p.gradient(split_rect, pill_r, &[top, bottom]);
            p.border(split_rect.inset(0.5), (pill_r - 0.5).max(0.0), border, 0.9);
        } else if split_hovered {
            let bg = if slot.action.kind == HUD_ACTION_CANCEL {
                pal.cancel_hover_bg
            } else if slot.action.kind == HUD_ACTION_COPY {
                pal.copy_hover_bg
            } else if pressed == Some(slot.action) {
                pal.hover_border
            } else {
                pal.hover_bg
            };
            p.rect(split_rect, pill_r, bg);
            p.border(
                split_rect.inset(0.5),
                (pill_r - 0.5).max(0.0),
                pal.hover_border,
                0.75,
            );
        }

        let icon_name = match (slot.action.kind, slot.action.u32_arg) {
            (HUD_ACTION_TOOL, 2) => match state.shape {
                14 => "shape-circle",
                13 => "shape-square",
                4 => "shape-line",
                5 => "shape-arrow",
                _ => slot.icon,
            },
            (HUD_ACTION_TOOL, 8) if hud_effect_is_blur(state.effect) => "blur",
            (HUD_ACTION_LONGSHOT, _) if state.longshot => "longshot-stop",
            (HUD_ACTION_LONGSHOT, _) if state.trim_state != 0 => "crop",
            _ => slot.icon,
        };
        let color = if slot.action.kind == HUD_ACTION_CANCEL {
            pal.cancel_ink
        } else if selected {
            if slot.action.kind == HUD_ACTION_LONGSHOT && state.longshot {
                pal.longshot_ink
            } else {
                pal.input_focus_border
            }
        } else {
            pal.ink
        };
        p.icon(icon_name, color_paint::centered(slot.rect, 24.), color);
        if let Some((chev, menu)) = slot.chevron {
            let chev_color = if selected {
                pal.input_focus_border
            } else if hovered == Some(action_open(menu)) {
                pal.ink
            } else if split_hovered {
                pal.hover_muted
            } else {
                pal.muted
            };
            p.icon(
                "chevron",
                HudRectF {
                    x: chev.x + 1.0,
                    y: chev.y + 11.0,
                    width: 12.0,
                    height: 12.0,
                },
                chev_color,
            );
        }
    }

    for x in &layout.dividers {
        let y = layout.params_y() - 40.;
        p.line((*x, y), (*x, y + 24.), pal.divider, 1.);
    }

    if state.tool != 0 || layout.top_colors {
        for (i, color) in QUICK_COLORS.into_iter().enumerate() {
            let dot = layout.color_box(i);
            p.swatch(dot, color, state, &pal);
        }
        p.spectrum(layout.color_box(QUICK_COLORS.len()), state, &pal);
    }
    if state.tool != 0 {
        let x = layout.params_x();
        p.line(
            (b.x + 14.0, layout.params_y() - 5.),
            (b.x + b.width - 14.0, layout.params_y() - 5.),
            pal.divider,
            1.0,
        );
        let y = layout.params_y();
        let shape_mode = is_effect_shape_mode(state);
        let is_blur = hud_effect_is_blur(state.effect);
        p.text(
            fonts_ref,
            if shape_mode {
                if is_blur { "模糊度" } else { "块大小" }
            } else if matches!(state.tool, 10 | 11) {
                "字号"
            } else {
                "粗细"
            },
            if layout.top_colors { x - 106. } else { x + 12. },
            y + 6.0,
            11.5,
            pal.muted,
        );
        let range = state_value_range(state);
        let current_val = state_value(state);
        let pointer = (state.pointer.x, state.pointer.y);
        if layout.top_colors {
            for (i, n) in state_presets(state).into_iter().enumerate() {
                let r = layout.preset(i);
                let active = current_val == n;
                let enabled = (range.min..=range.max).contains(&n);
                if active || (enabled && r.contains(pointer)) {
                    p.rect(r.inset(1.), 7., pal.hover_bg);
                }
                let size = 4. + 3. * i as f32;
                let c = if !enabled {
                    pal.divider
                } else if active {
                    pal.input_focus_border
                } else {
                    pal.ink
                };
                p.rect(color_paint::centered(r, size), size / 2., c);
            }
        }
        draw_slider(
            &mut p,
            HudRectF {
                x: x + 48.0,
                y,
                width: 132.0,
                height: 28.0,
            },
            current_val as f32,
            range.min as f32,
            range.max as f32,
            &pal,
        );
        let num_text = unsafe { state.number_input_text.as_str() };
        let input_slot = if shape_mode { 2 } else { 1 };
        let value = if state.number_input_active == input_slot {
            num_text.to_owned()
        } else {
            current_val.to_string()
        };
        draw_number(
            &mut p,
            fonts_ref,
            HudRectF {
                x: x + 188.0,
                y,
                width: 48.0,
                height: 28.0,
            },
            &value,
            state.number_input_active == input_slot,
            &pal,
        );
        if !(shape_mode && is_blur) {
            p.text(fonts_ref, "px", x + 242.0, y + 7.0, 11.0, pal.muted);
        }
        p.line(
            (x + 268.0, y + 4.0),
            (x + 268.0, y + 24.0),
            pal.divider,
            1.0,
        );
        let label = match state.tool {
            1 => "自由笔".into(),
            2 => "矩形".into(),
            4 => "直线".into(),
            5 => "箭头".into(),
            7 => "荧光笔".into(),
            8 => {
                let eff = if is_blur { "高斯模糊" } else { "马赛克" };
                match hud_effect_shape(state.effect) {
                    HUD_EFFECT_SHAPE_RECT => format!("{eff} · 矩形"),
                    HUD_EFFECT_SHAPE_SQUARE => format!("{eff} · 方形"),
                    HUD_EFFECT_SHAPE_CIRCLE => format!("{eff} · 圆形"),
                    HUD_EFFECT_SHAPE_ELLIPSE => format!("{eff} · 椭圆"),
                    _ => eff.into(),
                }
            }
            10 => "文字".into(),
            11 => format!("下一个：{}", state.next_number),
            12 => "橡皮擦".into(),
            13 => "方形".into(),
            14 => "圆形".into(),
            _ => String::new(),
        };
        let label_w = font_measure(fonts_ref, &label, 11.5, 200.);
        if layout.top_colors {
            p.text(
                fonts_ref,
                &label,
                x - 138. - label_w,
                y + 6.5,
                11.5,
                pal.ink,
            );
            p.line((x - 121., y + 6.), (x - 121., y + 22.), pal.divider, 1.);
            let mut c = state.color.to_array();
            if matches!(state.tool, 8 | 12) {
                c = pal.muted;
            }
            if state.tool == 7 {
                c = highlight_color(c);
            }
            let base = x + 286.;
            let mut path = PathBuilder::new();
            path.move_to(base, y + 21.);
            path.cubic_to(base + 18., y + 5., base + 36., y + 2., base + 26., y + 13.);
            path.cubic_to(base + 6., y + 35., base + 59., y + 4., base + 56., y + 13.);
            path.cubic_to(
                base + 52.,
                y + 23.,
                base + 71.,
                y + 16.,
                base + 78.,
                y + 13.,
            );
            if let Some(path) = path.finish() {
                p.pm.stroke_path(
                    &path,
                    &paint(c),
                    &Stroke {
                        width: (current_val as f32).clamp(1., 11.),
                        line_cap: LineCap::Round,
                        ..Default::default()
                    },
                    p.transform,
                    None,
                );
            }
        } else if b.width >= label_w + 476. {
            p.text(
                fonts_ref,
                &label,
                b.x + b.width - 14. - label_w,
                y + 6.5,
                11.5,
                pal.muted,
            );
        }
        if is_effect_brush(state) {
            let y = layout.params_y() + if b.width < 464. { 84. } else { 42. };
            p.text(
                fonts_ref,
                if is_blur { "模糊度" } else { "块大小" },
                b.x + 12.0,
                y + 6.0,
                11.5,
                pal.muted,
            );
            let s_range = state.blur_strength_range;
            draw_slider(
                &mut p,
                HudRectF {
                    x: b.x + 65.0,
                    y,
                    width: b.width - 140.0,
                    height: 28.0,
                },
                state.strength as f32,
                s_range.min as f32,
                s_range.max as f32,
                &pal,
            );
            let value = if state.number_input_active == 2 {
                num_text.to_owned()
            } else {
                state.strength.to_string()
            };
            draw_number(
                &mut p,
                fonts_ref,
                HudRectF {
                    x: b.x + b.width - 60.0,
                    y,
                    width: 48.0,
                    height: 28.0,
                },
                &value,
                state.number_input_active == 2,
                &pal,
            );
        }
    }
    true
}

extern "C" fn v1_draw_menu(
    canvas: *mut HudCanvasC,
    logical: HudSizeU,
    s: HudRectF,
    state: *const HudStateC,
    fonts: *const HudFontApiC,
    backdrop: *const HudBackdropC,
) -> bool {
    let Some(state) = (unsafe { state.as_ref() }) else {
        return false;
    };
    let menu = state.menu;
    if menu == HUD_MENU_NONE {
        return true;
    }
    let Some(mut p) = (unsafe { painter_from_canvas(canvas) }) else {
        return false;
    };
    let fonts_ref = unsafe { fonts.as_ref() };
    let pal = UiPalette::for_mode(state.dark);
    let m = menu_box_impl(state, (logical.width, logical.height), s, menu);
    p.panel(
        m,
        if menu == HUD_MENU_COLORS { 19. } else { 14. },
        unsafe { backdrop.as_ref() },
        &pal,
    );
    if menu == HUD_MENU_COLORS {
        color_paint::draw(&mut p, m, state, &pal, fonts_ref);
    } else if menu == HUD_MENU_EFFECTS {
        let pointer = (state.pointer.x, state.pointer.y);
        let is_blur = hud_effect_is_blur(state.effect);
        let active_shape = hud_effect_shape(state.effect);
        for (blur, label) in [(false, "马赛克"), (true, "高斯模糊")] {
            let r = effect_tab_box(m, blur);
            let selected = is_blur == blur;
            if r.contains(pointer) && !selected {
                p.rect(r, 8.0, pal.menu_item_hover);
            } else if selected {
                p.gradient(r, 8.0, &[pal.menu_selected_top, pal.menu_selected_bottom]);
                p.border(r.inset(0.5), 7.5, pal.menu_selected_border, 0.8);
            }
            let lw = font_measure(fonts_ref, label, 11.5, r.width);
            p.text(
                fonts_ref,
                label,
                r.x + (r.width - lw) * 0.5,
                r.y + 8.5,
                11.5,
                if selected { pal.active_ink } else { pal.ink },
            );
        }
        p.line(
            (m.x + 10.0, m.y + 45.0),
            (m.x + m.width - 10.0, m.y + 45.0),
            pal.divider,
            1.0,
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
            let selected = active_shape == shape_id;
            p.menu_row(r, &pal, selected, r.contains(pointer), state.dark);
            p.icon(
                icon,
                HudRectF {
                    x: r.x + 10.0,
                    y: r.y + 9.0,
                    width: 18.0,
                    height: 18.0,
                },
                if selected { pal.active_ink } else { pal.ink },
            );
            p.text(
                fonts_ref,
                label,
                r.x + 40.0,
                r.y + 9.0,
                12.0,
                if selected { pal.active_ink } else { pal.ink },
            );
        }
    } else {
        let pointer = (state.pointer.x, state.pointer.y);
        let items: &[(&str, &str, bool)] = &[
            ("矩形", "shape-rectangle", state.shape == 2),
            ("圆形", "shape-circle", state.shape == 14),
            ("方形", "shape-square", state.shape == 13),
            ("直线", "shape-line", state.shape == 4),
            ("箭头", "shape-arrow", state.shape == 5),
        ];
        for (i, (label, icon, selected)) in items.iter().enumerate() {
            let r = menu_item_box(m, i);
            p.menu_row(r, &pal, *selected, r.contains(pointer), state.dark);
            p.icon(
                icon,
                HudRectF {
                    x: r.x + 10.0,
                    y: r.y + 9.0,
                    width: 18.0,
                    height: 18.0,
                },
                if *selected { pal.active_ink } else { pal.ink },
            );
            p.text(
                fonts_ref,
                label,
                r.x + 40.0,
                r.y + 9.0,
                12.0,
                if *selected { pal.active_ink } else { pal.ink },
            );
        }
    }
    true
}

/// 默认主题静态 `BabryHudV1` 函数虚表。
pub static DEFAULT_HUD_V1: BabryHudV1 = BabryHudV1 {
    abi_version: BABRY_HUD_ABI_VERSION,
    id: HudStrC::from_str("default"),
    name: HudStrC::from_str("默认主题"),
    shadow_margin: v1_shadow_margin,
    needs_backdrop: v1_needs_backdrop,
    selection_border: v1_selection_border,
    handle_boxes: v1_handle_boxes,
    toolbar_bounds: v1_toolbar_bounds,
    menu_bounds: v1_menu_bounds,
    hit_test: v1_hit_test,
    slider_value: v1_slider_value,
    adjust_color: v1_adjust_color,
    tooltip_query: v1_tooltip_query,
    label_box: v1_label_box,
    selection_label_box: v1_selection_label_box,
    banner_box: v1_banner_box,
    error_box: v1_error_box,
    context_menu_size: v1_context_menu_size,
    context_item_box: v1_context_item_box,
    context_hit: v1_context_hit,
    draw_panel: v1_draw_panel,
    draw_handle: v1_draw_handle,
    draw_label: v1_draw_label,
    draw_notice: v1_draw_notice,
    draw_tooltip: v1_draw_tooltip,
    draw_context_menu: v1_draw_context_menu,
    draw_toolbar: v1_draw_toolbar,
    draw_menu: v1_draw_menu,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_menu_keeps_selection_on_hover_without_changing_light_hover() {
        let row = |dark, selected, hovered| {
            let mut image = Pixmap::new(96, 32).unwrap();
            let mut painter = Painter {
                pm: image.as_mut(),
                transform: Transform::identity(),
            };
            painter.menu_row(
                HudRectF {
                    x: 0.,
                    y: 0.,
                    width: 96.,
                    height: 32.,
                },
                &UiPalette::for_mode(dark),
                selected,
                hovered,
                dark,
            );
            image.take()
        };
        assert_eq!(row(true, true, true), row(true, true, false));
        assert_ne!(row(true, true, true), row(true, false, true));
        assert_eq!(row(false, true, true), row(false, false, true));
        assert_ne!(row(false, true, true), row(false, true, false));
    }

    #[test]
    fn div255_is_exact_for_full_u8_product_range() {
        for v in 0..=65_025u32 {
            assert_eq!(div255(v), v / 255, "mismatch at {v}");
        }
    }

    #[test]
    fn box_blur_rgb_matches_reference_column_pass() {
        let (w, h, radius) = (19, 13, 3);
        let orig: Vec<[u32; 3]> = (0..(w * h))
            .map(|i| {
                [
                    ((i * 37) % 256) as u32,
                    ((i * 73) % 256) as u32,
                    ((i * 19) % 256) as u32,
                ]
            })
            .collect();
        let mut fast = orig.clone();
        let mut tmp = vec![[0u32; 3]; w * h];
        let mut col_sums = Vec::new();
        box_blur_rgb(&mut fast, &mut tmp, &mut col_sums, w, h, radius);

        let mut reference = orig;
        let window = (radius * 2 + 1) as u32;
        let mut ref_tmp = vec![[0u32; 3]; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0u32; 3];
                for dx in -(radius as isize)..=(radius as isize) {
                    let sx = (x as isize + dx).clamp(0, w as isize - 1) as usize;
                    for c in 0..3 {
                        sum[c] += reference[y * w + sx][c];
                    }
                }
                ref_tmp[y * w + x] = [sum[0] / window, sum[1] / window, sum[2] / window];
            }
        }
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0u32; 3];
                for dy in -(radius as isize)..=(radius as isize) {
                    let sy = (y as isize + dy).clamp(0, h as isize - 1) as usize;
                    for c in 0..3 {
                        sum[c] += ref_tmp[sy * w + x][c];
                    }
                }
                reference[y * w + x] = [sum[0] / window, sum[1] / window, sum[2] / window];
            }
        }
        assert_eq!(fast, reference);
    }

    #[test]
    fn frosted_backdrop_caches_and_invalidates_on_overlap_change() {
        GLASS_CACHE.with(|c| c.borrow_mut().entries.clear());
        let (w, h) = (120u32, 80u32);
        let stride = w * 4;
        let mut bg = vec![0u8; (stride * h) as usize];
        for (i, px) in bg.chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(&[(i * 5) as u8, (i * 11) as u8, 200, 255]);
        }
        let make_backdrop = |sel_x, sel_y, sel_w, sel_h| HudBackdropC {
            kind: HUD_BACKDROP_SHM_BGRA,
            _pad: [0; 3],
            data: bg.as_ptr(),
            len: bg.len(),
            width: w,
            height: h,
            stride,
            sel_x,
            sel_y,
            sel_w,
            sel_h,
            physical_w: w,
            physical_h: h,
            logical_w: w,
            logical_h: h,
        };
        let rect = HudRectF {
            x: 10.0,
            y: 10.0,
            width: 40.0,
            height: 20.0,
        };
        let mut target = Pixmap::new(w, h).unwrap();
        let mut painter = Painter {
            pm: target.as_mut(),
            transform: Transform::identity(),
        };
        assert!(painter.fill_frosted_backdrop(
            rect,
            4.0,
            &make_backdrop(90, 60, 20, 10),
            [255, 255, 255, 160],
            [240, 240, 240, 160],
        ));
        assert_eq!(GLASS_CACHE.with(|c| c.borrow().entries.len()), 1);

        // Moving selection outside the panel's blur padding must reuse the cached glass entry.
        assert!(painter.fill_frosted_backdrop(
            rect,
            4.0,
            &make_backdrop(100, 65, 10, 10),
            [255, 255, 255, 160],
            [240, 240, 240, 160],
        ));
        assert_eq!(GLASS_CACHE.with(|c| c.borrow().entries.len()), 1);

        // Moving selection to overlap the panel invalidates and inserts a second entry.
        assert!(painter.fill_frosted_backdrop(
            rect,
            4.0,
            &make_backdrop(15, 12, 20, 15),
            [255, 255, 255, 160],
            [240, 240, 240, 160],
        ));
        assert_eq!(GLASS_CACHE.with(|c| c.borrow().entries.len()), 2);
    }
}
