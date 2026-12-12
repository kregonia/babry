//! 原生编辑器的逻辑像素布局、Apple 风格磨砂玻璃绘制与控件命中测试。
use crate::{
    config::{ToolSizeConfig, ToolsConfig},
    core::RectPx,
    font::Fonts,
    shm_image::ShmImage,
};
use std::{sync::OnceLock, time::Instant};
use svgtypes::{SimplePathSegment, SimplifyingPathParser};
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path,
    PathBuilder, Pattern, Pixmap, PixmapMut, Point, SpreadMode, Stroke, Transform,
};

#[path = "native_icons.rs"]
mod icons;

type ColorValue = [u8; 4];
const WHITE: ColorValue = [255, 255, 255, 255];

/// 选区边框主色（浅蓝），跟随浅/深色主题。
pub fn selection_border(dark: bool) -> ColorValue {
    if dark {
        [140, 200, 255, 255]
    } else {
        [68, 152, 238, 255]
    }
}

struct UiPalette {
    panel_top: ColorValue,
    panel_bottom: ColorValue,
    panel_outer_border: ColorValue,
    panel_inner_top: ColorValue,
    panel_inner_bottom: ColorValue,
    ink: ColorValue,
    muted: ColorValue,
    divider: ColorValue,
    active_ink: ColorValue,
    hover_bg: ColorValue,
    hover_border: ColorValue,
    copy_hover_bg: ColorValue,
    longshot_top: ColorValue,
    longshot_bottom: ColorValue,
    longshot_border: ColorValue,
    slider_track: ColorValue,
    slider_active: ColorValue,
    slider_knob_border: ColorValue,
    input_bg: ColorValue,
    input_border: ColorValue,
    input_focus_border: ColorValue,
    input_text: ColorValue,
    swatch_ring: ColorValue,
    snapped_top: ColorValue,
    snapped_bottom: ColorValue,
    snapped_border: ColorValue,
    snapped_text: ColorValue,
    menu_item_hover: ColorValue,
    menu_selected_top: ColorValue,
    menu_selected_bottom: ColorValue,
    menu_selected_border: ColorValue,
    danger_text: ColorValue,
}

impl UiPalette {
    fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                panel_top: [28, 33, 46, 224],
                panel_bottom: [17, 21, 31, 232],
                panel_outer_border: [0, 0, 0, 128],
                panel_inner_top: [140, 200, 255, 62],
                panel_inner_bottom: [255, 255, 255, 18],
                ink: [236, 242, 252, 255],
                muted: [154, 168, 192, 255],
                divider: [255, 255, 255, 32],
                active_ink: [12, 26, 46, 255],
                hover_bg: [144, 204, 255, 30],
                hover_border: [144, 204, 255, 62],
                copy_hover_bg: [140, 230, 184, 64],
                longshot_top: [232, 98, 138, 235],
                longshot_bottom: [202, 70, 112, 235],
                longshot_border: [255, 186, 208, 170],
                slider_track: [255, 255, 255, 40],
                slider_active: [140, 200, 255, 255],
                slider_knob_border: [140, 200, 255, 190],
                input_bg: [12, 16, 24, 212],
                input_border: [255, 255, 255, 42],
                input_focus_border: [140, 200, 255, 255],
                input_text: [240, 246, 255, 255],
                swatch_ring: [255, 255, 255, 86],
                snapped_top: [140, 230, 184, 242],
                snapped_bottom: [124, 222, 172, 246],
                snapped_border: [192, 250, 220, 190],
                snapped_text: [14, 42, 28, 255],
                menu_item_hover: [140, 200, 255, 28],
                menu_selected_top: [140, 200, 255, 230],
                menu_selected_bottom: [112, 180, 248, 230],
                menu_selected_border: [200, 230, 255, 160],
                danger_text: [247, 152, 182, 255],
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
                divider: [26, 44, 72, 30],
                active_ink: [12, 30, 56, 255],
                hover_bg: [56, 132, 224, 24],
                hover_border: [56, 132, 224, 58],
                copy_hover_bg: [176, 236, 204, 248],
                longshot_top: [230, 96, 136, 235],
                longshot_bottom: [204, 72, 114, 235],
                longshot_border: [255, 196, 214, 180],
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
            }
        }
    }
}

pub mod overview;
pub mod picker;
pub mod reading;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Popup {
    Hint(&'static str),
    Reading(Instant, usize, usize, usize, Option<reading::Hit>),
}
pub use picker::{Pick, Picker, SWATCHES, Track};
pub const QUICK_COLORS: [ColorValue; 5] = [
    [255, 59, 48, 255],
    [255, 214, 10, 255],
    [10, 132, 255, 255],
    [52, 199, 89, 255],
    WHITE,
];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoxF {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
impl BoxF {
    pub fn contains(self, p: (f64, f64)) -> bool {
        p.0 >= f64::from(self.x)
            && p.0 < f64::from(self.x + self.width)
            && p.1 >= f64::from(self.y)
            && p.1 < f64::from(self.y + self.height)
    }
    fn inset(self, padding: f32) -> Self {
        Self {
            x: self.x + padding,
            y: self.y + padding,
            width: (self.width - padding * 2.0).max(0.0),
            height: (self.height - padding * 2.0).max(0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    Shapes,
    Effects,
    Colors,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Tool(u8),
    Open(Menu),
    Shape(u8),
    Effect(u8),
    Color(ColorValue),
    Picker(Pick),
    Preset(u32),
    Undo,
    Redo,
    Ocr,
    Pin,
    Save,
    Cancel,
    Copy,
    /// 以当前选区开始滚动长截图。
    Longshot,
    Grip,
    Width,
    Number,
    Strength,
    StrengthNumber,
    Blank,
    Dismiss,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Info,
    Success,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub kind: NoticeKind,
    pub expires_at: Option<Instant>,
}

/// 磨砂玻璃采样背景来源。
#[derive(Clone, Copy)]
pub enum Backdrop<'a> {
    /// Wayland 子表面使用原始截图 + 选区外暗化遮罩采样并实时高斯模糊。
    Shm {
        source: &'a ShmImage,
        selection: RectPx,
        physical: (u32, u32),
        logical: (u32, u32),
    },
    /// 整帧软件合成模式直接读取当前已绘制好的背景像素。
    LiveFrame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolSlot {
    Rectangle = 0,
    Square = 1,
    Circle = 2,
    Line = 3,
    Arrow = 4,
    Pen = 5,
    Text = 6,
    Number = 7,
    Mosaic = 8,
    Blur = 9,
    Eraser = 10,
    Highlighter = 11,
}

impl ToolSlot {
    pub fn from_ui(tool: u8, effect: u8) -> Option<Self> {
        match (tool, effect) {
            (2, _) => Some(Self::Rectangle),
            (13, _) => Some(Self::Square),
            (14, _) => Some(Self::Circle),
            (4, _) => Some(Self::Line),
            (5, _) => Some(Self::Arrow),
            (1, _) => Some(Self::Pen),
            (10, _) => Some(Self::Text),
            (11, _) => Some(Self::Number),
            (8, 1) | (9, _) => Some(Self::Blur),
            (8, _) => Some(Self::Mosaic),
            (12, _) => Some(Self::Eraser),
            (7, _) => Some(Self::Highlighter),
            _ => None,
        }
    }

    pub fn range(self, config: &ToolsConfig) -> ToolSizeConfig {
        match self {
            Self::Rectangle => config.rectangle,
            Self::Square => config.square,
            Self::Circle => config.circle,
            Self::Line => config.line,
            Self::Arrow => config.arrow,
            Self::Pen => config.pen,
            Self::Text => config.text,
            Self::Number => config.number,
            Self::Mosaic => config.mosaic,
            Self::Blur => config.blur,
            Self::Eraser => config.eraser,
            Self::Highlighter => config.highlighter,
        }
    }
}

fn default_tool_values(config: &ToolsConfig) -> [u32; 12] {
    [
        config.rectangle.default,
        config.square.default,
        config.circle.default,
        config.line.default,
        config.arrow.default,
        config.pen.default,
        config.text.default,
        config.number.default,
        config.mosaic.default,
        config.blur.default,
        config.eraser.default,
        config.highlighter.default,
    ]
}

pub struct EditorUi {
    pub editing: bool,
    pub tool: u8,
    pub shape: u8,
    pub effect: u8,
    pub color: ColorValue,
    pub picker: Picker,
    pub tools: ToolsConfig,
    pub tool_values: [u32; 12],
    pub strength: u32,
    pub next_number: u32,
    pub toolbar_position: Option<(f32, f32)>,
    pub menu: Option<Menu>,
    pub pointer: (f64, f64),
    pub pressed: Option<Action>,
    pub number_input: Option<(bool, String)>,
    pub error: Option<String>,
    pub notice: Option<Notice>,
    /// 仅当用户在配置中启用并配置了 OCR 后端时显示 OCR 按钮。
    pub ocr_enabled: bool,
    pub ocr_busy: bool,
    pub ocr_result: Option<Box<reading::Panel>>,
    /// 长截图进行中：长截图按钮高亮并显示为“停止”。
    pub longshot: bool,
    /// 拼接完成后，长截图按钮切换裁剪预览。
    pub trim: Option<bool>,
    /// 控件对齐的逻辑网格步长；使控件边缘落在整数物理像素上。
    pub grid: f32,
    /// 工具栏与选区控件主题：true 为深色，false 为浅色。
    pub dark: bool,
}
impl Default for EditorUi {
    fn default() -> Self {
        Self::with_tools(ToolsConfig::default())
    }
}

impl EditorUi {
    pub fn with_tools(tools: ToolsConfig) -> Self {
        Self {
            editing: false,
            tool: 0,
            shape: 2,
            effect: 0,
            color: QUICK_COLORS[0],
            picker: Picker::default(),
            tools,
            tool_values: default_tool_values(&tools),
            strength: tools.blur_strength.default,
            next_number: 1,
            toolbar_position: None,
            menu: None,
            pointer: (-1.0, -1.0),
            pressed: None,
            number_input: None,
            error: None,
            notice: None,
            ocr_enabled: false,
            ocr_busy: false,
            ocr_result: None,
            longshot: false,
            trim: None,
            grid: 1.0,
            dark: true,
        }
    }
}

#[derive(Clone)]
struct ButtonSlot {
    rect: BoxF,
    action: Action,
    icon: &'static str,
    chevron: Option<(BoxF, Menu)>,
}

struct ToolbarLayout {
    bounds: BoxF,
    grip: BoxF,
    buttons: Vec<ButtonSlot>,
    dividers: Vec<f32>,
    shapes_anchor: f32,
    effects_anchor: f32,
    /// 宽屏时色板并入主行；窄屏保留参数行上的紧凑色板。
    top_colors: bool,
    wrapped: bool,
}
impl ToolbarLayout {
    fn params_y(&self) -> f32 {
        self.bounds.y + 54. + if self.wrapped { 42. } else { 0. }
    }

    fn color_box(&self, index: usize) -> BoxF {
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
        BoxF {
            x: x + index as f32 * step,
            y,
            width: step,
            height: 34.,
        }
    }
    fn preset(&self, i: usize) -> BoxF {
        BoxF {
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

impl EditorUi {
    pub fn active_slot(&self) -> Option<ToolSlot> {
        ToolSlot::from_ui(self.tool, self.effect)
    }

    pub fn tool_value(&self, slot: ToolSlot) -> u32 {
        self.tool_values[slot as usize]
    }

    pub fn value_range(&self) -> ToolSizeConfig {
        self.active_slot()
            .map_or(self.tools.rectangle, |slot| slot.range(&self.tools))
    }

    pub fn value(&self) -> u32 {
        self.active_slot()
            .map_or(self.tools.rectangle.default, |slot| {
                self.tool_values[slot as usize]
            })
    }

    pub fn set_value(&mut self, value: u32) {
        if let Some(slot) = self.active_slot() {
            let range = slot.range(&self.tools);
            self.tool_values[slot as usize] = range.clamp(value);
        }
    }

    pub fn strength_range(&self) -> ToolSizeConfig {
        self.tools.blur_strength
    }

    pub fn set_strength(&mut self, value: u32) {
        self.strength = self.tools.blur_strength.clamp(value);
    }

    pub fn set_notice(
        &mut self,
        text: impl Into<String>,
        kind: NoticeKind,
        ttl: Option<std::time::Duration>,
    ) {
        self.notice = Some(Notice {
            text: text.into(),
            kind,
            expires_at: ttl.map(|d| Instant::now() + d),
        });
    }

    pub fn active_banner(&self) -> Option<(&str, NoticeKind)> {
        if let Some(error) = &self.error {
            return Some((error.as_str(), NoticeKind::Error));
        }
        self.notice
            .as_ref()
            .map(|notice| (notice.text.as_str(), notice.kind))
    }

    pub fn tick_notice(&mut self) -> bool {
        if let Some(expires) = self.notice.as_ref().and_then(|notice| notice.expires_at)
            && Instant::now() >= expires
        {
            self.notice = None;
            return true;
        }
        false
    }

    fn layout_spec(&self, screen: (u32, u32), selection: BoxF) -> ToolbarLayout {
        let mut items: Vec<Option<(Action, &'static str, Option<Menu>)>> = vec![
            Some((Action::Tool(2), "shape-rectangle", Some(Menu::Shapes))),
            Some((Action::Tool(1), "pen", None)),
            Some((Action::Tool(10), "mark", None)),
            Some((Action::Tool(11), "number", None)),
            Some((Action::Tool(8), "effects", Some(Menu::Effects))),
            Some((Action::Tool(12), "eraser", None)),
            Some((Action::Tool(7), "highlight", None)),
            None,
            Some((Action::Undo, "undo", None)),
            Some((Action::Redo, "redo", None)),
            None,
        ];
        if self.ocr_enabled {
            items.push(Some((Action::Ocr, "ocr", None)));
        }
        items.extend([
            Some((Action::Longshot, "longshot", None)),
            Some((Action::Pin, "pin", None)),
            Some((Action::Save, "save", None)),
            Some((Action::Copy, "copy", None)),
            Some((Action::Cancel, "cancle", None)),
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
        let mut height = if self.tool == 0 {
            52.0
        } else if self.tool == 8 && self.effect == 1 {
            136.0
        } else {
            94.0
        };
        if wrapped {
            height += 42.;
        }
        if self.tool != 0 && width < 464. {
            height += 42.;
        }
        let (raw_x, raw_y) = self.toolbar_position.unwrap_or_else(|| {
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
        });
        let bounds = BoxF {
            x: snap(
                raw_x.clamp(8.0, (screen.0 as f32 - width - 8.0).max(8.0)),
                self.grid,
            ),
            y: snap(
                raw_y.clamp(8.0, (screen.1 as f32 - height - 8.0).max(8.0)),
                self.grid,
            ),
            width,
            height,
        };

        let grip = BoxF {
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
                    let rect = BoxF {
                        x: cursor,
                        y: row_y,
                        width: btn,
                        height: btn,
                    };
                    let chevron = menu.map(|m| {
                        let cbox = BoxF {
                            x: rect.x + rect.width,
                            y: rect.y,
                            width: chev,
                            height: btn,
                        };
                        match m {
                            Menu::Shapes => shapes_anchor = rect.x,
                            Menu::Effects => effects_anchor = rect.x,
                            Menu::Colors => {}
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

    pub fn toolbar(&self, screen: (u32, u32), selection: BoxF) -> BoxF {
        self.layout_spec(screen, selection).bounds
    }

    pub fn menu_box(&self, screen: (u32, u32), selection: BoxF, menu: Menu) -> BoxF {
        let layout = self.layout_spec(screen, selection);
        let toolbar = layout.bounds;
        let (anchor_x, anchor_y, width, height) = match menu {
            Menu::Shapes => (layout.shapes_anchor, toolbar.y + 9.0, 160.0, 194.0),
            Menu::Effects => (layout.effects_anchor, toolbar.y + 9.0, 160.0, 86.0),
            Menu::Colors => {
                let anchor = layout.color_box(QUICK_COLORS.len());
                return picker::bounds(toolbar, anchor, screen, self.grid);
            }
        };
        let y = if anchor_y >= height + 8.0 {
            anchor_y - height - 8.0
        } else {
            anchor_y + 44.0
        };
        BoxF {
            x: snap(
                anchor_x.clamp(8.0, (screen.0 as f32 - width - 8.0).max(8.0)),
                self.grid,
            ),
            y: snap(
                y.clamp(8.0, (screen.1 as f32 - height - 8.0).max(8.0)),
                self.grid,
            ),
            width,
            height,
        }
    }

    pub fn hit(&self, screen: (u32, u32), selection: BoxF, p: (f64, f64)) -> Option<Action> {
        if !self.editing || self.picker.sampling {
            return None;
        }
        if let Some(menu) = self.menu {
            let bounds = self.menu_box(screen, selection, menu);
            if !bounds.contains(p) {
                if menu != Menu::Colors || !self.toolbar(screen, selection).contains(p) {
                    return Some(Action::Dismiss);
                }
            } else {
                match menu {
                    Menu::Colors => return Some(picker::hit(self, bounds, p)),
                    _ => {
                        let items: &[Action] = if menu == Menu::Shapes {
                            &[
                                Action::Shape(2),
                                Action::Shape(14),
                                Action::Shape(13),
                                Action::Shape(4),
                                Action::Shape(5),
                            ]
                        } else {
                            &[Action::Effect(0), Action::Effect(1)]
                        };
                        for (index, action) in items.iter().enumerate() {
                            if menu_item_box(bounds, index).contains(p) {
                                return Some(*action);
                            }
                        }
                    }
                }
                return Some(Action::Blank);
            }
        }
        let layout = self.layout_spec(screen, selection);
        if !layout.bounds.contains(p) {
            return None;
        }
        for (bounds, action) in self.controls_from(&layout) {
            if bounds.contains(p) {
                return Some(action);
            }
        }
        Some(Action::Blank)
    }

    fn presets(&self) -> [u32; 4] {
        if matches!(self.tool, 10 | 11) {
            [12, 18, 24, 36]
        } else {
            [2, 4, 8, 16]
        }
    }
    fn controls_from(&self, layout: &ToolbarLayout) -> Vec<(BoxF, Action)> {
        let b = layout.bounds;
        let mut controls = vec![(layout.grip, Action::Grip)];
        for slot in &layout.buttons {
            controls.push((slot.rect, slot.action));
            if let Some((chev_box, menu)) = slot.chevron {
                controls.push((chev_box, Action::Open(menu)));
            }
        }
        if self.tool != 0 || layout.top_colors {
            for (i, color) in QUICK_COLORS.into_iter().enumerate() {
                controls.push((layout.color_box(i), Action::Color(color)));
            }
            controls.push((
                layout.color_box(QUICK_COLORS.len()),
                Action::Open(Menu::Colors),
            ));
        }
        if self.tool != 0 {
            let y = layout.params_y();
            let x = layout.params_x();
            if layout.top_colors {
                let range = self.value_range();
                for (i, n) in self.presets().into_iter().enumerate() {
                    if (range.min..=range.max).contains(&n) {
                        controls.push((layout.preset(i), Action::Preset(n)))
                    }
                }
            }
            controls.extend([
                (
                    BoxF {
                        x: x + 48.0,
                        y,
                        width: 132.0,
                        height: 28.0,
                    },
                    Action::Width,
                ),
                (
                    BoxF {
                        x: x + 188.0,
                        y,
                        width: 48.0,
                        height: 28.0,
                    },
                    Action::Number,
                ),
            ]);
            if self.tool == 8 && self.effect == 1 {
                let sy = layout.params_y() + if b.width < 464. { 84. } else { 42. };
                controls.push((
                    BoxF {
                        x: b.x + 65.0,
                        y: sy,
                        width: b.width - 140.0,
                        height: 28.0,
                    },
                    Action::Strength,
                ));
                controls.push((
                    BoxF {
                        x: b.x + b.width - 60.0,
                        y: sy,
                        width: 48.0,
                        height: 28.0,
                    },
                    Action::StrengthNumber,
                ));
            }
        }
        controls
    }

    // 文字结果和工具提示互斥，复用同一个 Wayland 子表面。
    pub fn popup(
        &self,
        screen: (u32, u32),
        selection: BoxF,
        fonts: &mut Fonts,
    ) -> Option<(BoxF, Popup)> {
        if let Some(panel) = &self.ocr_result {
            return Some((panel.bounds, panel.key(self.pointer)));
        }
        self.tooltip(screen, selection, fonts)
            .map(|(b, text)| (b, Popup::Hint(text)))
    }

    pub fn tooltip(
        &self,
        screen: (u32, u32),
        selection: BoxF,
        fonts: &mut Fonts,
    ) -> Option<(BoxF, &'static str)> {
        if !self.editing
            || self.menu.is_some()
            || self.picker.sampling
            || self.number_input.is_some()
        {
            return None;
        }
        let hovered = self.hit(screen, selection, self.pointer)?;
        let text = match hovered {
            Action::Tool(2) => "形状 (矩形/圆/线/箭头)",
            Action::Open(Menu::Shapes) => "切换形状",
            Action::Tool(1) => "画笔",
            Action::Tool(10) => "文字",
            Action::Tool(11) => "递增序号",
            Action::Tool(8) => "马赛克 / 模糊",
            Action::Open(Menu::Effects) => "切换效果",
            Action::Tool(12) => "橡皮擦",
            Action::Tool(7) => "荧光笔",
            Action::Undo => "撤销 (Ctrl+Z)",
            Action::Redo => "重做 (Ctrl+Shift+Z)",
            Action::Ocr => {
                if self.ocr_busy {
                    "正在识别文字…"
                } else {
                    "OCR 文字识别"
                }
            }
            Action::Longshot => {
                if let Some(shown) = self.trim {
                    if shown {
                        "收起裁剪预览"
                    } else {
                        "显示裁剪预览"
                    }
                } else if self.longshot {
                    "停止长截图"
                } else {
                    "滚动长截图"
                }
            }
            Action::Pin => "贴图到桌面",
            Action::Save => "保存 PNG (Ctrl+S)",
            Action::Copy => "复制到剪贴板 (Ctrl+C)",
            Action::Cancel => "取消 (Esc)",
            Action::Grip => "拖动工具栏",
            Action::Open(Menu::Colors) => "更多颜色",
            _ => return None,
        };
        let layout = self.layout_spec(screen, selection);
        let anchor = self
            .controls_from(&layout)
            .into_iter()
            .find(|(_, action)| *action == hovered)
            .map(|(boxf, _)| boxf)?;
        let text_w = fonts.measure(text, 11.5, f32::INFINITY).0;
        let width = (text_w + 18.0).ceil();
        let height = 26.0;
        let center_x = anchor.x + anchor.width * 0.5;
        let x = snap(
            (center_x - width * 0.5).clamp(8.0, (screen.0 as f32 - width - 8.0).max(8.0)),
            self.grid,
        );
        let above = layout.bounds.y - height - 8.0;
        let y = if above >= 8.0 {
            above
        } else {
            (layout.bounds.y + layout.bounds.height + 8.0)
                .min((screen.1 as f32 - height - 8.0).max(8.0))
        };
        Some((
            BoxF {
                x,
                y: snap(y, self.grid),
                width,
                height,
            },
            text,
        ))
    }

    pub fn slider(&mut self, screen: (u32, u32), selection: BoxF, p: (f64, f64), strength: bool) {
        let layout = self.layout_spec(screen, selection);
        let b = layout.bounds;
        let range = if strength {
            self.strength_range()
        } else {
            self.value_range()
        };
        let (x, w) = if strength {
            (b.x + 65.0, b.width - 140.0)
        } else {
            (layout.params_x() + 48.0, 132.0)
        };
        let (min, max) = (range.min as f32, range.max as f32);
        let fraction = ((p.0 as f32 - x) / w).clamp(0.0, 1.0);
        let value = if max <= min {
            range.min
        } else {
            (min + fraction * (max - min)).round() as u32
        };
        if strength {
            self.set_strength(value);
        } else {
            self.set_value(value);
        }
    }
}

fn menu_item_box(b: BoxF, index: usize) -> BoxF {
    BoxF {
        x: b.x + 7.0,
        y: b.y + 7.0 + index as f32 * 36.0,
        width: b.width - 14.0,
        height: 36.0,
    }
}

pub fn logical_selection(rect: RectPx, physical: (u32, u32), logical: (u32, u32)) -> BoxF {
    let sx = logical.0 as f32 / physical.0.max(1) as f32;
    let sy = logical.1 as f32 / physical.1.max(1) as f32;
    BoxF {
        x: rect.x as f32 * sx,
        y: rect.y as f32 * sy,
        width: rect.width as f32 * sx,
        height: rect.height as f32 * sy,
    }
}

// 图标只解析一次；全部图标统一在 24×24 网格绘制。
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
                    BoxF {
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

fn rounded(b: BoxF, r: f32) -> Option<Path> {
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

fn paint(color: ColorValue) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(color[0], color[1], color[2], color[3]);
    p
}

/// 三遍可分离盒式模糊近似平滑高斯模糊（O(1) 滑窗）。
fn box_blur_rgb(buf: &mut [[u32; 3]], tmp: &mut [[u32; 3]], w: usize, h: usize, radius: usize) {
    let window = (radius * 2 + 1) as u32;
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
            tmp[row + x] = [sum[0] / window, sum[1] / window, sum[2] / window];
            let remove = (x as isize - radius as isize).clamp(0, w as isize - 1) as usize;
            let add = (x as isize + radius as isize + 1).clamp(0, w as isize - 1) as usize;
            let cr = buf[row + remove];
            let ca = buf[row + add];
            sum[0] = sum[0] + ca[0] - cr[0];
            sum[1] = sum[1] + ca[1] - cr[1];
            sum[2] = sum[2] + ca[2] - cr[2];
        }
    }
    for x in 0..w {
        let mut sum = [0u32; 3];
        for dy in -(radius as isize)..=(radius as isize) {
            let sy = dy.clamp(0, h as isize - 1) as usize;
            let c = tmp[sy * w + x];
            sum[0] += c[0];
            sum[1] += c[1];
            sum[2] += c[2];
        }
        for y in 0..h {
            buf[y * w + x] = [sum[0] / window, sum[1] / window, sum[2] / window];
            let remove = (y as isize - radius as isize).clamp(0, h as isize - 1) as usize;
            let add = (y as isize + radius as isize + 1).clamp(0, h as isize - 1) as usize;
            let cr = tmp[remove * w + x];
            let ca = tmp[add * w + x];
            sum[0] = sum[0] + ca[0] - cr[0];
            sum[1] = sum[1] + ca[1] - cr[1];
            sum[2] = sum[2] + ca[2] - cr[2];
        }
    }
}

struct Painter<'a> {
    pm: PixmapMut<'a>,
    transform: Transform,
}

impl Painter<'_> {
    fn fill(&mut self, path: &Path, p: &Paint<'_>) {
        self.pm
            .fill_path(path, p, FillRule::Winding, self.transform, None);
    }

    fn rect(&mut self, b: BoxF, r: f32, color: ColorValue) {
        if let Some(path) = rounded(b, r) {
            self.fill(&path, &paint(color));
        }
    }

    fn border(&mut self, b: BoxF, r: f32, color: ColorValue, width: f32) {
        if let Some(path) = rounded(b, r) {
            let stroke = Stroke {
                width,
                ..Stroke::default()
            };
            self.pm
                .stroke_path(&path, &paint(color), &stroke, self.transform, None);
        }
    }

    fn gradient_border(&mut self, b: BoxF, r: f32, colors: &[ColorValue], width: f32) {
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

    fn gradient(&mut self, b: BoxF, r: f32, colors: &[ColorValue]) {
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

    fn line(&mut self, a: (f32, f32), b: (f32, f32), color: ColorValue, width: f32) {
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

    fn text(
        &mut self,
        fonts: &mut Fonts,
        value: &str,
        x: f32,
        y: f32,
        size: f32,
        color: ColorValue,
    ) {
        let p = paint(color);
        fonts.text(value, x, y, size, 1000.0, |path| self.fill(path, &p));
    }

    fn icon(&mut self, name: &str, b: BoxF, color: ColorValue) {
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

    fn shadow(&mut self, b: BoxF, r: f32) {
        for i in (1..=10).rev() {
            let spread = i as f32 * 0.95;
            let alpha = ((11 - i) / 2 + 2) as u8;
            self.rect(
                BoxF {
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

    /// 磨砂玻璃面板：支持背景实时高斯模糊 + 色彩鲜活度提升 + 主题内外描边。
    #[allow(clippy::too_many_arguments)]
    fn panel_glass(
        &mut self,
        b: BoxF,
        r: f32,
        backdrop: Option<Backdrop<'_>>,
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
        b: BoxF,
        r: f32,
        backdrop: Backdrop<'_>,
        tint_top: ColorValue,
        tint_bottom: ColorValue,
    ) -> bool {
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
        let mut samples = vec![[0u32; 3]; sw * sh];

        match backdrop {
            Backdrop::Shm {
                source,
                selection,
                physical,
                logical,
            } => {
                let (pw, ph) = (source.width() as i32, source.height() as i32);
                let (lw, lh) = (logical.0.max(1) as f32, logical.1.max(1) as f32);
                let scale_x = physical.0 as f32 / lw;
                let scale_y = physical.1 as f32 / lh;
                for gy in 0..sh {
                    let ly = b.y + (gy as f32 - pad as f32 + 0.5) / gh as f32 * b.height;
                    let py = ((ly * scale_y).round() as i32).clamp(0, ph - 1);
                    let outside_y = py < selection.y || py >= selection.bottom();
                    for gx in 0..sw {
                        let lx = b.x + (gx as f32 - pad as f32 + 0.5) / gw as f32 * b.width;
                        let px = ((lx * scale_x).round() as i32).clamp(0, pw - 1);
                        let rgb = source.rgba(px as u32, py as u32);
                        let outside = outside_y || px < selection.x || px >= selection.right();
                        samples[gy * sw + gx] = if outside {
                            // 选区外覆盖了 [0, 0, 0, 0x99] 暗色遮罩，采样时同步乘入。
                            [
                                (u32::from(rgb[0]) * 102) / 255,
                                (u32::from(rgb[1]) * 102) / 255,
                                (u32::from(rgb[2]) * 102) / 255,
                            ]
                        } else {
                            [u32::from(rgb[0]), u32::from(rgb[1]), u32::from(rgb[2])]
                        };
                    }
                }
            }
            Backdrop::LiveFrame => {
                let (pm_w, pm_h) = (self.pm.width() as i32, self.pm.height() as i32);
                let data = self.pm.data_mut();
                for gy in 0..sh {
                    let ly = b.y + (gy as f32 - pad as f32 + 0.5) / gh as f32 * b.height;
                    let py = ((ly * sy + self.transform.ty).round() as i32).clamp(0, pm_h - 1);
                    for gx in 0..sw {
                        let lx = b.x + (gx as f32 - pad as f32 + 0.5) / gw as f32 * b.width;
                        let px = ((lx * sx + self.transform.tx).round() as i32).clamp(0, pm_w - 1);
                        let idx = (py as usize * pm_w as usize + px as usize) * 4;
                        samples[gy * sw + gx] = [
                            u32::from(data[idx]),
                            u32::from(data[idx + 1]),
                            u32::from(data[idx + 2]),
                        ];
                    }
                }
            }
        }

        let mut tmp = vec![[0u32; 3]; sw * sh];
        for _ in 0..3 {
            box_blur_rgb(&mut samples, &mut tmp, sw, sh, 5);
        }

        let Some(mut glass) = Pixmap::new(gw as u32, gh as u32) else {
            return false;
        };
        let out = glass.data_mut();
        let denom = (gh.saturating_sub(1)).max(1) as i32;
        for y in 0..gh {
            let t = y as i32;
            let tr =
                tint_top[0] as i32 + ((tint_bottom[0] as i32 - tint_top[0] as i32) * t) / denom;
            let tg =
                tint_top[1] as i32 + ((tint_bottom[1] as i32 - tint_top[1] as i32) * t) / denom;
            let tb =
                tint_top[2] as i32 + ((tint_bottom[2] as i32 - tint_top[2] as i32) * t) / denom;
            let ta =
                tint_top[3] as i32 + ((tint_bottom[3] as i32 - tint_top[3] as i32) * t) / denom;
            let inv_a = 255 - ta;
            for x in 0..gw {
                let c = samples[(y + pad) * sw + (x + pad)];
                let (r, g, bl) = (c[0] as i32, c[1] as i32, c[2] as i32);
                // 适度提升色度饱和（Vibrancy），让底层色彩透过磨砂层自然泛光。
                let luma = (77 * r + 150 * g + 29 * bl) >> 8;
                let vr = (luma + ((r - luma) * 124) / 100).clamp(0, 255);
                let vg = (luma + ((g - luma) * 124) / 100).clamp(0, 255);
                let vb = (luma + ((bl - luma) * 124) / 100).clamp(0, 255);
                let h = ((x as u32).wrapping_mul(0x9E37_79B9)
                    ^ (y as u32).wrapping_mul(0x85EB_CA6B))
                .rotate_left(13)
                .wrapping_mul(0xC2B2_AE35);
                let dither = ((h >> 28) % 3) as i32 - 1;
                let idx = (y * gw + x) * 4;
                out[idx] = ((vr * inv_a + tr * ta) / 255 + dither).clamp(0, 255) as u8;
                out[idx + 1] = ((vg * inv_a + tg * ta) / 255 + dither).clamp(0, 255) as u8;
                out[idx + 2] = ((vb * inv_a + tb * ta) / 255 + dither).clamp(0, 255) as u8;
                out[idx + 3] = 255;
            }
        }

        let pattern = Pattern::new(
            glass.as_ref(),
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

    fn panel(&mut self, b: BoxF, r: f32, backdrop: Option<Backdrop<'_>>, pal: &UiPalette) {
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

/// 输入与输出均为预乘 RGBA；调用方提交到 Wayland 前只交换 R/B 通道。
/// 绘制平面的变换：平面左上角位于逻辑坐标 `origin`，按输出缩放映射到物理像素。
pub fn plane_transform(origin: (f32, f32), scale: f32) -> Transform {
    Transform::from_translate(-origin.0, -origin.1).post_scale(scale, scale)
}

fn snap(value: f32, grid: f32) -> f32 {
    if grid > 1.0 {
        (value / grid).round() * grid
    } else {
        value.round()
    }
}

/// 阴影超出控件边界的逻辑像素数；平面需包含这部分透明边距。
pub const SHADOW_MARGIN: f32 = 12.0;

/// 选区尺寸与吸附状态标签的位置（按文字宽度自适应）。
pub fn label_box(s: BoxF, text: &str, fonts: &mut Fonts, grid: f32) -> BoxF {
    let text_w = fonts.measure(text, 12.0, 420.0).0;
    let width = (text_w + 22.0).max(96.0).ceil();
    let y = if s.y >= 36.0 { s.y - 34.0 } else { s.y + 8.0 };
    BoxF {
        x: snap(s.x.max(8.0), grid),
        y: snap(y.max(8.0), grid),
        width,
        height: 26.0,
    }
}

/// 尺寸标签尽量留在框外。贴屏幕边缘时也要能看到层级和完整尺寸。
pub fn selection_label_box(
    s: BoxF,
    text: &str,
    fonts: &mut Fonts,
    ui: &EditorUi,
    screen: (u32, u32),
) -> BoxF {
    let mut b = label_box(s, text, fonts, ui.grid);
    let w = screen.0 as f32;
    let h = screen.1 as f32;
    let clamp = |p: f32, limit: f32| snap(p, ui.grid).clamp(8., limit.max(8.));
    b.x = clamp(b.x, w - b.width - 8.);
    let toolbar = ui.editing.then(|| ui.toolbar(screen, s));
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

/// 提示/错误条的位置与尺寸。
pub fn banner_box(screen: (u32, u32), text: &str, fonts: &mut Fonts, grid: f32) -> BoxF {
    let text_w = fonts.measure(text, 12.5, 500.0).0;
    let width = (text_w + 46.0)
        .clamp(220.0, 560.0)
        .min((screen.0 as f32 - 16.0).max(160.0));
    BoxF {
        x: snap(((screen.0 as f32 - width) * 0.5).max(8.0), grid),
        y: snap(20.0, grid),
        width,
        height: 40.0,
    }
}

pub fn error_box(screen: (u32, u32), grid: f32) -> BoxF {
    let width = 520.0_f32.min((screen.0 as f32 - 16.0).max(160.0));
    BoxF {
        x: snap(((screen.0 as f32 - width) * 0.5).max(8.0), grid),
        y: snap(20.0, grid),
        width,
        height: 40.0,
    }
}

/// 四个选区角点方块手柄：9×9 逻辑像素，圆角 2.2，界定选区四角位置。
pub fn handle_boxes(s: BoxF) -> [BoxF; 4] {
    let (right, bottom) = (s.x + s.width, s.y + s.height);
    [(s.x, s.y), (right, s.y), (right, bottom), (s.x, bottom)].map(|(x, y)| BoxF {
        x: x - 4.5,
        y: y - 4.5,
        width: 9.0,
        height: 9.0,
    })
}

fn painter<'a>(
    bytes: &'a mut [u8],
    size: (u32, u32),
    transform: Transform,
) -> Result<Painter<'a>, String> {
    let pm = PixmapMut::from_bytes(bytes, size.0, size.1).ok_or("绘制平面尺寸无效")?;
    Ok(Painter { pm, transform })
}

/// 绘制一个四角方块手柄；`b` 为手柄在平面中的逻辑位置。
pub fn draw_handle(
    bytes: &mut [u8],
    size: (u32, u32),
    transform: Transform,
    b: BoxF,
    dark: bool,
) -> Result<(), String> {
    let mut p = painter(bytes, size, transform)?;
    let rim = selection_border(dark);
    p.rect(
        BoxF {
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
    Ok(())
}

/// 绘制选区尺寸或吸附状态标签（吸附时使用薄荷绿胶囊，否则使用磨砂胶囊）。
#[allow(clippy::too_many_arguments)]
pub fn draw_label(
    bytes: &mut [u8],
    size: (u32, u32),
    transform: Transform,
    b: BoxF,
    text: &str,
    fonts: &mut Fonts,
    backdrop: Option<Backdrop<'_>>,
    dark: bool,
    snapped: bool,
) -> Result<(), String> {
    let mut p = painter(bytes, size, transform)?;
    let pal = UiPalette::for_mode(dark);
    if snapped {
        p.shadow(b, 8.0);
        p.gradient(b, 8.0, &[pal.snapped_top, pal.snapped_bottom]);
        p.border(b.inset(0.4), 7.6, pal.snapped_border, 0.95);
        p.text(fonts, text, b.x + 11.0, b.y + 5.5, 12.0, pal.snapped_text);
    } else {
        p.panel(b, 8.0, backdrop, &pal);
        p.text(fonts, text, b.x + 11.0, b.y + 5.5, 12.0, pal.ink);
    }
    Ok(())
}

/// 绘制顶部提示/错误横幅（磨砂胶囊）。
#[allow(clippy::too_many_arguments)]
pub fn draw_notice(
    bytes: &mut [u8],
    size: (u32, u32),
    transform: Transform,
    b: BoxF,
    message: &str,
    kind: NoticeKind,
    fonts: &mut Fonts,
    backdrop: Option<Backdrop<'_>>,
    dark: bool,
) -> Result<(), String> {
    let mut p = painter(bytes, size, transform)?;
    let pal = UiPalette::for_mode(dark);
    let (top, bottom, dot) = match (dark, kind) {
        (true, NoticeKind::Error) => ([104, 34, 54, 224], [74, 24, 40, 232], [247, 152, 182, 255]),
        (true, NoticeKind::Success) => ([24, 62, 50, 220], [16, 46, 36, 228], [140, 230, 184, 255]),
        (true, NoticeKind::Info) => ([28, 44, 68, 220], [18, 30, 48, 228], [140, 200, 255, 255]),
        (false, NoticeKind::Error) => (
            [254, 234, 241, 240],
            [250, 218, 230, 244],
            [212, 72, 120, 255],
        ),
        (false, NoticeKind::Success) => (
            [224, 250, 236, 240],
            [206, 242, 222, 244],
            [38, 148, 96, 255],
        ),
        (false, NoticeKind::Info) => (
            [234, 244, 255, 240],
            [218, 234, 252, 244],
            [48, 132, 224, 255],
        ),
    };
    p.panel_glass(
        b,
        14.0,
        backdrop,
        top,
        bottom,
        pal.panel_outer_border,
        pal.panel_inner_top,
        pal.panel_inner_bottom,
    );
    p.rect(
        BoxF {
            x: b.x + 14.0,
            y: b.y + (b.height - 8.0) * 0.5,
            width: 8.0,
            height: 8.0,
        },
        4.0,
        dot,
    );
    p.text(fonts, message, b.x + 30.0, b.y + 11.5, 12.5, pal.ink);
    Ok(())
}

pub fn draw_error(
    bytes: &mut [u8],
    size: (u32, u32),
    transform: Transform,
    b: BoxF,
    error: &str,
    fonts: &mut Fonts,
    dark: bool,
) -> Result<(), String> {
    draw_notice(
        bytes,
        size,
        transform,
        b,
        error,
        NoticeKind::Error,
        fonts,
        None,
        dark,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn draw_popup(
    bytes: &mut [u8],
    size: (u32, u32),
    transform: Transform,
    b: BoxF,
    popup: Popup,
    fonts: &mut Fonts,
    backdrop: Option<Backdrop<'_>>,
    ui: &EditorUi,
) -> Result<(), String> {
    if let Popup::Hint(label) = popup {
        return draw_tooltip(bytes, size, transform, b, label, fonts, backdrop, ui.dark);
    }
    if let Some(panel) = &ui.ocr_result {
        panel.draw(
            &mut painter(bytes, size, transform)?,
            fonts,
            ui.dark,
            ui.pointer,
        );
    }
    Ok(())
}

/// 绘制工具按钮悬停 Tooltip（小巧磨砂胶囊）。
#[allow(clippy::too_many_arguments)]
pub fn draw_tooltip(
    bytes: &mut [u8],
    size: (u32, u32),
    transform: Transform,
    b: BoxF,
    label: &str,
    fonts: &mut Fonts,
    backdrop: Option<Backdrop<'_>>,
    dark: bool,
) -> Result<(), String> {
    let mut p = painter(bytes, size, transform)?;
    let pal = UiPalette::for_mode(dark);
    p.panel(b, 9.0, backdrop, &pal);
    p.text(fonts, label, b.x + 9.0, b.y + 5.5, 11.5, pal.ink);
    Ok(())
}

/// 右键菜单：每项高度、宽度和内边距（逻辑像素）。
pub const CONTEXT_ITEM: f32 = 32.0;
pub const CONTEXT_WIDTH: f32 = 156.0;
const CONTEXT_PADDING: f32 = 6.0;

pub fn context_menu_size(items: usize) -> (f32, f32) {
    (
        CONTEXT_WIDTH,
        CONTEXT_PADDING * 2.0 + CONTEXT_ITEM * items as f32,
    )
}

pub fn context_item_box(index: usize) -> BoxF {
    BoxF {
        x: CONTEXT_PADDING,
        y: CONTEXT_PADDING + CONTEXT_ITEM * index as f32,
        width: CONTEXT_WIDTH - CONTEXT_PADDING * 2.0,
        height: CONTEXT_ITEM,
    }
}

pub fn context_hit(items: usize, p: (f64, f64)) -> Option<usize> {
    (0..items).find(|&i| context_item_box(i).contains(p))
}

#[allow(clippy::too_many_arguments)]
pub fn draw_context_menu(
    bytes: &mut [u8],
    size: (u32, u32),
    transform: Transform,
    origin: (f32, f32),
    items: &[&str],
    hover: Option<usize>,
    danger: Option<usize>,
    fonts: &mut Fonts,
    dark: bool,
) -> Result<(), String> {
    let mut p = painter(bytes, size, transform)?;
    let pal = UiPalette::for_mode(dark);
    let (w, h) = context_menu_size(items.len());
    p.panel(
        BoxF {
            x: origin.0,
            y: origin.1,
            width: w,
            height: h,
        },
        14.0,
        None,
        &pal,
    );
    for (i, label) in items.iter().enumerate() {
        let b = context_item_box(i);
        let b = BoxF {
            x: b.x + origin.0,
            y: b.y + origin.1,
            ..b
        };
        if hover == Some(i) {
            p.rect(b, 8.0, pal.menu_item_hover);
        }
        let color = if danger == Some(i) {
            pal.danger_text
        } else {
            pal.ink
        };
        p.text(fonts, label, b.x + 12.0, b.y + 8.5, 13.0, color);
    }
    Ok(())
}

/// 长截图控制条的逻辑尺寸（不含阴影）。
pub const LONGSHOT_PANEL: (f32, f32) = (340.0, 44.0);

/// 绘制磨砂玻璃胶囊工具栏（含阴影）。`logical` 为输出逻辑尺寸，`s` 为逻辑选区。
#[allow(clippy::too_many_arguments)]
pub fn draw_toolbar(
    bytes: &mut [u8],
    size: (u32, u32),
    transform: Transform,
    logical: (u32, u32),
    s: BoxF,
    ui: &EditorUi,
    fonts: &mut Fonts,
    backdrop: Option<Backdrop<'_>>,
) -> Result<(), String> {
    let mut p = painter(bytes, size, transform)?;
    let pal = UiPalette::for_mode(ui.dark);
    let layout = ui.layout_spec(logical, s);
    let b = layout.bounds;
    let panel_r = 19.;
    p.panel(b, panel_r, backdrop, &pal);
    let hovered = ui.hit(logical, s, ui.pointer);

    if hovered == Some(Action::Grip) {
        p.rect(layout.grip, 11.0, pal.hover_bg);
    }
    p.icon(
        "grip",
        BoxF {
            x: layout.grip.x + 3.0,
            y: layout.grip.y + 7.0,
            width: 16.0,
            height: 20.0,
        },
        pal.muted,
    );

    for slot in &layout.buttons {
        let selected = match slot.action {
            Action::Tool(2) => matches!(ui.tool, 2 | 4 | 5 | 13 | 14),
            Action::Tool(t) => ui.tool == t,
            Action::Longshot => ui.longshot || ui.trim == Some(true),
            Action::Ocr => ui.ocr_busy,
            _ => false,
        };
        let split_rect = match slot.chevron {
            Some((chev, _)) => BoxF {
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
                .is_some_and(|(_, menu)| hovered == Some(Action::Open(menu)));
        let pill_r: f32 = 10.;

        if selected {
            let (top, bottom, border) = if slot.action == Action::Longshot && ui.longshot {
                (pal.longshot_top, pal.longshot_bottom, pal.longshot_border)
            } else {
                (pal.hover_bg, pal.hover_bg, pal.hover_border)
            };
            p.gradient(split_rect, pill_r, &[top, bottom]);
            p.border(split_rect.inset(0.5), (pill_r - 0.5).max(0.0), border, 0.9);
        } else if split_hovered {
            let bg = if slot.action == Action::Cancel {
                [247, 152, 182, 48]
            } else if slot.action == Action::Copy {
                pal.copy_hover_bg
            } else if ui.pressed == Some(slot.action) {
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

        let icon_name = match slot.action {
            Action::Tool(2) => match ui.shape {
                14 => "shape-circle",
                13 => "shape-square",
                4 => "shape-line",
                5 => "shape-arrow",
                _ => slot.icon,
            },
            Action::Tool(8) if ui.effect == 1 => "blur",
            Action::Longshot if ui.longshot => "longshot-stop",
            Action::Longshot if ui.trim.is_some() => "crop",
            _ => slot.icon,
        };
        let color = if slot.action == Action::Cancel {
            [246, 89, 87, 255]
        } else if selected {
            if slot.action == Action::Longshot && ui.longshot {
                WHITE
            } else {
                pal.input_focus_border
            }
        } else {
            pal.ink
        };
        p.icon(icon_name, slot.rect.centered(24.), color);
        if let Some((chev, menu)) = slot.chevron {
            let chev_color = if selected {
                pal.input_focus_border
            } else if hovered == Some(Action::Open(menu)) {
                pal.ink
            } else {
                pal.muted
            };
            p.icon(
                "chevron",
                BoxF {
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

    if ui.tool != 0 || layout.top_colors {
        for (i, color) in QUICK_COLORS.into_iter().enumerate() {
            let dot = layout.color_box(i);
            p.swatch(dot, color, ui, &pal);
        }
        p.spectrum(layout.color_box(QUICK_COLORS.len()), ui, &pal);
    }
    if ui.tool != 0 {
        let x = layout.params_x();
        p.line(
            (b.x + 14.0, layout.params_y() - 5.),
            (b.x + b.width - 14.0, layout.params_y() - 5.),
            pal.divider,
            1.0,
        );
        let y = layout.params_y();
        p.text(
            fonts,
            if matches!(ui.tool, 10 | 11) {
                "字号"
            } else {
                "粗细"
            },
            if layout.top_colors { x - 106. } else { x + 12. },
            y + 6.0,
            11.5,
            pal.muted,
        );
        let range = ui.value_range();
        if layout.top_colors {
            for (i, n) in ui.presets().into_iter().enumerate() {
                let r = layout.preset(i);
                let active = ui.value() == n;
                let enabled = (range.min..=range.max).contains(&n);
                if active || (enabled && r.contains(ui.pointer)) {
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
                p.rect(r.centered(size), size / 2., c);
            }
        }
        draw_slider(
            &mut p,
            BoxF {
                x: x + 48.0,
                y,
                width: 132.0,
                height: 28.0,
            },
            ui.value() as f32,
            range.min as f32,
            range.max as f32,
            &pal,
        );
        let value = ui
            .number_input
            .as_ref()
            .filter(|(strength, _)| !*strength)
            .map(|(_, s)| s.clone())
            .unwrap_or_else(|| ui.value().to_string());
        number(
            &mut p,
            fonts,
            BoxF {
                x: x + 188.0,
                y,
                width: 48.0,
                height: 28.0,
            },
            &value,
            ui.number_input.as_ref().is_some_and(|(s, _)| !*s),
            &pal,
        );
        p.text(fonts, "px", x + 242.0, y + 7.0, 11.0, pal.muted);
        p.line(
            (x + 268.0, y + 4.0),
            (x + 268.0, y + 24.0),
            pal.divider,
            1.0,
        );
        let label = match ui.tool {
            1 => "自由笔".into(),
            2 => "矩形".into(),
            4 => "直线".into(),
            5 => "箭头".into(),
            7 => "荧光笔".into(),
            8 if ui.effect == 1 => "高斯模糊".into(),
            8 => "马赛克".into(),
            10 => "文字".into(),
            11 => format!("下一个：{}", ui.next_number),
            12 => "橡皮擦".into(),
            13 => "方形".into(),
            14 => "圆形".into(),
            _ => String::new(),
        };
        let label_w = fonts.measure(&label, 11.5, 200.).0;
        if layout.top_colors {
            p.text(fonts, &label, x - 138. - label_w, y + 6.5, 11.5, pal.ink);
            p.line((x - 121., y + 6.), (x - 121., y + 22.), pal.divider, 1.);
            let mut c = ui.color;
            if matches!(ui.tool, 8 | 12) {
                c = pal.muted
            }
            if ui.tool == 7 {
                c = crate::marks::highlight_color(c)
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
                        width: (ui.value() as f32).clamp(1., 11.),
                        line_cap: LineCap::Round,
                        ..Default::default()
                    },
                    p.transform,
                    None,
                );
            }
        } else if b.width >= label_w + 476. {
            p.text(
                fonts,
                &label,
                b.x + b.width - 14. - label_w,
                y + 6.5,
                11.5,
                pal.muted,
            );
        }
        if ui.tool == 8 && ui.effect == 1 {
            let y = layout.params_y() + if b.width < 464. { 84. } else { 42. };
            p.text(fonts, "模糊度", b.x + 12.0, y + 6.0, 11.5, pal.muted);
            let s_range = ui.strength_range();
            draw_slider(
                &mut p,
                BoxF {
                    x: b.x + 65.0,
                    y,
                    width: b.width - 140.0,
                    height: 28.0,
                },
                ui.strength as f32,
                s_range.min as f32,
                s_range.max as f32,
                &pal,
            );
            let value = ui
                .number_input
                .as_ref()
                .filter(|(strength, _)| *strength)
                .map(|(_, s)| s.clone())
                .unwrap_or_else(|| ui.strength.to_string());
            number(
                &mut p,
                fonts,
                BoxF {
                    x: b.x + b.width - 60.0,
                    y,
                    width: 48.0,
                    height: 28.0,
                },
                &value,
                ui.number_input.as_ref().is_some_and(|(s, _)| *s),
                &pal,
            );
        }
    }
    Ok(())
}

/// 绘制当前打开的下拉菜单（含磨砂玻璃与阴影）。
#[allow(clippy::too_many_arguments)]
pub fn draw_menu(
    bytes: &mut [u8],
    size: (u32, u32),
    transform: Transform,
    logical: (u32, u32),
    s: BoxF,
    ui: &EditorUi,
    fonts: &mut Fonts,
    backdrop: Option<Backdrop<'_>>,
) -> Result<(), String> {
    let Some(menu) = ui.menu else {
        return Ok(());
    };
    let mut p = painter(bytes, size, transform)?;
    let pal = UiPalette::for_mode(ui.dark);
    let m = ui.menu_box(logical, s, menu);
    p.panel(
        m,
        if menu == Menu::Colors { 19. } else { 14. },
        backdrop,
        &pal,
    );
    match menu {
        Menu::Colors => picker::draw(&mut p, m, ui, &pal, fonts),
        _ => {
            let items: &[(&str, &str, bool)] = if menu == Menu::Shapes {
                &[
                    ("矩形", "shape-rectangle", ui.shape == 2),
                    ("圆形", "shape-circle", ui.shape == 14),
                    ("方形", "shape-square", ui.shape == 13),
                    ("直线", "shape-line", ui.shape == 4),
                    ("箭头", "shape-arrow", ui.shape == 5),
                ]
            } else {
                &[
                    ("马赛克", "effects", ui.effect == 0),
                    ("高斯模糊", "blur", ui.effect == 1),
                ]
            };
            for (i, (label, icon, selected)) in items.iter().enumerate() {
                let r = menu_item_box(m, i);
                if r.contains(ui.pointer) {
                    p.rect(r, 9.0, pal.menu_item_hover);
                } else if *selected {
                    p.gradient(r, 9.0, &[pal.menu_selected_top, pal.menu_selected_bottom]);
                    p.border(r.inset(0.5), 8.5, pal.menu_selected_border, 0.8);
                }
                p.icon(
                    icon,
                    BoxF {
                        x: r.x + 10.0,
                        y: r.y + 9.0,
                        width: 18.0,
                        height: 18.0,
                    },
                    if *selected { pal.active_ink } else { pal.ink },
                );
                p.text(
                    fonts,
                    label,
                    r.x + 40.0,
                    r.y + 9.0,
                    12.0,
                    if *selected { pal.active_ink } else { pal.ink },
                );
            }
        }
    }
    Ok(())
}

fn draw_slider(p: &mut Painter<'_>, b: BoxF, value: f32, min: f32, max: f32, pal: &UiPalette) {
    let fraction = if max <= min {
        0.5
    } else {
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    };
    let y = b.y + 14.0;
    let x = b.x + fraction * b.width;
    p.line((b.x, y), (b.x + b.width, y), pal.slider_track, 3.5);
    p.line((b.x, y), (x, y), pal.slider_active, 3.5);
    let knob = BoxF {
        x: x - 6.5,
        y: y - 6.5,
        width: 13.0,
        height: 13.0,
    };
    p.rect(knob, 6.5, WHITE);
    p.border(knob, 6.5, pal.slider_knob_border, 1.2);
}

fn number(
    p: &mut Painter<'_>,
    fonts: &mut Fonts,
    b: BoxF,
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
    let text_w = fonts.measure(value, 12.0, b.width).0;
    let tx = b.x + ((b.width - text_w) * 0.5).max(4.0);
    p.text(fonts, value, tx, b.y + 6.5, 12.0, pal.input_text);
}

/// 画笔范围光标：`side`×`side` 的透明图，中心是直径 `diameter`（同一像素单位）的
/// 圆环——外圈黑、内圈白，深浅背景都能看清；中心再画一个小十字用于定位。
pub fn brush_cursor(diameter: f32, side: u32, unit: f32) -> Option<tiny_skia::Pixmap> {
    use tiny_skia::{Paint, PathBuilder, Stroke, Transform};
    let mut pixmap = tiny_skia::Pixmap::new(side.max(1), side.max(1))?;
    let c = side as f32 / 2.0;
    let r = (diameter / 2.0).max(unit);
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    let mut ring = |radius: f32, width: f32, value: u8| {
        if let Some(path) = PathBuilder::from_circle(c, c, radius.max(0.5)) {
            paint.set_color_rgba8(value, value, value, 255);
            let stroke = Stroke {
                width,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    };
    // 黑色描边包住白色圆环，白环正好落在作用范围边缘。
    ring(r, unit * 3.0, 0);
    ring(r, unit, 255);
    let arm = (unit * 4.0).min(r * 0.6).max(unit * 2.0);
    for (w, value) in [(unit * 3.0, 0), (unit, 255)] {
        let mut builder = PathBuilder::new();
        builder.move_to(c - arm, c);
        builder.line_to(c + arm, c);
        builder.move_to(c, c - arm);
        builder.line_to(c, c + arm);
        if let Some(path) = builder.finish() {
            paint.set_color_rgba8(value, value, value, 255);
            let stroke = Stroke {
                width: w,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }
    Some(pixmap)
}

#[cfg(test)]
mod shape_menu_tests {
    use super::*;
    use crate::pixels::{PixelSize, RgbaPixels};

    #[test]
    fn shape_menu_lists_line_and_arrow_after_basic_shapes() {
        let screen = (2048, 1152);
        let selection = BoxF {
            x: 0.0,
            y: 0.0,
            width: 2048.0,
            height: 1152.0,
        };
        let ui = EditorUi {
            editing: true,
            menu: Some(Menu::Shapes),
            ..Default::default()
        };
        let menu = ui.menu_box(screen, selection, Menu::Shapes);
        let pick = |i: usize| {
            ui.hit(
                screen,
                selection,
                (
                    f64::from(menu.x) + 75.0,
                    f64::from(menu.y) + 7.0 + 36.0 * i as f64 + 18.0,
                ),
            )
        };
        assert_eq!(pick(0), Some(Action::Shape(2)));
        assert_eq!(pick(3), Some(Action::Shape(4)));
        assert_eq!(pick(4), Some(Action::Shape(5)));
    }

    #[test]
    fn ocr_button_is_hidden_by_default_and_appears_when_enabled() {
        let screen = (1920, 1080);
        let selection = BoxF {
            x: 100.0,
            y: 100.0,
            width: 800.0,
            height: 600.0,
        };
        let without_ocr = EditorUi {
            editing: true,
            ocr_enabled: false,
            ..Default::default()
        };
        let with_ocr = EditorUi {
            editing: true,
            ocr_enabled: true,
            ..Default::default()
        };
        let layout_without = without_ocr.layout_spec(screen, selection);
        let layout_with = with_ocr.layout_spec(screen, selection);
        assert!(
            !layout_without
                .buttons
                .iter()
                .any(|slot| slot.action == Action::Ocr)
        );
        let ocr_slot = layout_with
            .buttons
            .iter()
            .find(|slot| slot.action == Action::Ocr)
            .expect("ocr slot present when enabled");
        assert!(layout_with.bounds.width > layout_without.bounds.width);
        assert_eq!(
            with_ocr.hit(
                screen,
                selection,
                (
                    f64::from(ocr_slot.rect.x + 16.0),
                    f64::from(ocr_slot.rect.y + 16.0),
                ),
            ),
            Some(Action::Ocr)
        );
    }

    #[test]
    fn palette_reflows_without_losing_hit_targets_or_slider_endpoints() {
        let selection = BoxF {
            x: 100.,
            y: 80.,
            width: 500.,
            height: 300.,
        };
        for (screen, wide) in [((1920, 1080), true), ((720, 600), false)] {
            let mut ui = EditorUi {
                editing: true,
                tool: 1,
                ..Default::default()
            };
            let layout = ui.layout_spec(screen, selection);
            assert_eq!(layout.top_colors, wide);
            let center = |r: BoxF| {
                (
                    f64::from(r.x + r.width / 2.),
                    f64::from(r.y + r.height / 2.),
                )
            };
            for (i, expected) in QUICK_COLORS
                .into_iter()
                .map(Action::Color)
                .chain([Action::Open(Menu::Colors)])
                .enumerate()
            {
                let dot = layout.color_box(i);
                assert_eq!(dot.y < layout.bounds.y + 48., wide);
                assert_eq!(ui.hit(screen, selection, center(dot)), Some(expected));
            }
            let (track, _) = ui
                .controls_from(&layout)
                .into_iter()
                .find(|(_, a)| *a == Action::Width)
                .unwrap();
            assert_eq!(
                ui.hit(screen, selection, center(track)),
                Some(Action::Width)
            );
            for (pos, value) in [
                (track.x, ui.value_range().min),
                (track.x + track.width, ui.value_range().max),
            ] {
                ui.slider(screen, selection, (f64::from(pos), center(track).1), false);
                assert_eq!(ui.value(), value);
            }
        }
    }
    #[test]
    fn frosted_glass_blurs_underlying_shm_colors_within_toolbar() {
        let (pw, ph) = (400u32, 200u32);
        let mut bytes = vec![0u8; (pw * ph * 4) as usize];
        for y in 0..ph {
            for x in 0..pw {
                let rgb = if x < pw / 2 {
                    [240, 80, 90, 255]
                } else {
                    [70, 170, 250, 255]
                };
                let idx = ((y * pw + x) * 4) as usize;
                bytes[idx..idx + 4].copy_from_slice(&rgb);
            }
        }
        let shm = ShmImage::from_rgba(
            &RgbaPixels::from_rgba(PixelSize::new(pw, ph).unwrap(), bytes).unwrap(),
        )
        .unwrap();
        let mut out = vec![0u8; (pw * ph * 4) as usize];
        let selection = RectPx::new(0, 0, pw, ph);
        let mut ui = EditorUi {
            editing: true,
            ocr_enabled: true,
            ..Default::default()
        };
        ui.toolbar_position = Some((10.0, 20.0));
        let mut fonts = Fonts::new();
        draw_toolbar(
            &mut out,
            (pw, ph),
            Transform::identity(),
            (pw, ph),
            BoxF {
                x: 0.0,
                y: 0.0,
                width: pw as f32,
                height: ph as f32,
            },
            &ui,
            &mut fonts,
            Some(Backdrop::Shm {
                source: &shm,
                selection,
                physical: (pw, ph),
                logical: (pw, ph),
            }),
        )
        .unwrap();
        let left_px = &out[(44 * pw as usize + 30) * 4..];
        let right_px = &out[(44 * pw as usize + (pw as usize - 30)) * 4..];
        assert!(left_px[0] > right_px[0]);
        assert!(right_px[2] > left_px[2]);
    }

    #[test]
    fn per_tool_size_config_preserves_independent_defaults_and_bounds() {
        let tools = ToolsConfig {
            rectangle: ToolSizeConfig::new(2, 24, 3),
            eraser: ToolSizeConfig::new(8, 128, 32),
            text: ToolSizeConfig::new(10, 96, 30),
            blur_strength: ToolSizeConfig::new(2, 40, 14),
            ..ToolsConfig::default()
        };

        let mut ui = EditorUi::with_tools(tools);
        ui.editing = true;

        ui.tool = 2;
        assert_eq!(ui.value(), 3);
        ui.set_value(99);
        assert_eq!(ui.value(), 24);

        ui.tool = 12;
        assert_eq!(ui.value(), 32);
        ui.set_value(4);
        assert_eq!(ui.value(), 8);
        ui.set_value(100);
        assert_eq!(ui.value(), 100);

        ui.tool = 2;
        assert_eq!(ui.value(), 24);

        ui.tool = 10;
        assert_eq!(ui.value(), 30);

        assert_eq!(ui.strength, 14);
        ui.set_strength(99);
        assert_eq!(ui.strength, 40);
        ui.set_strength(1);
        assert_eq!(ui.strength, 2);
    }

    #[test]
    fn hierarchy_label_is_visible_near_screen_edges() {
        let mut fonts = Fonts::new();
        let ui = EditorUi {
            grid: 4.,
            ..Default::default()
        };
        for (x, y) in [(790., 10.), (790., 580.), (0., 0.)] {
            let s = BoxF {
                x,
                y,
                width: 10.,
                height: 10.,
            };
            let b =
                selection_label_box(s, "1152 × 720  ·  区域  12/14", &mut fonts, &ui, (800, 600));
            assert!(b.x >= 8. && b.x + b.width <= 792.);
            assert!(b.y >= 8. && b.y + b.height <= 592.);
            assert!(b.y + b.height < s.y || b.y > s.y + s.height);
        }
    }

    #[test]
    fn handle_boxes_places_four_corner_squares() {
        let s = BoxF {
            x: 100.0,
            y: 200.0,
            width: 300.0,
            height: 150.0,
        };
        let corners = handle_boxes(s);
        assert_eq!(corners.len(), 4);
        let expected_centers = [
            (100.0, 200.0),
            (400.0, 200.0),
            (400.0, 350.0),
            (100.0, 350.0),
        ];
        for (boxf, (cx, cy)) in corners.into_iter().zip(expected_centers) {
            assert_eq!(boxf.width, 9.0);
            assert_eq!(boxf.height, 9.0);
            assert!((boxf.x + boxf.width * 0.5 - cx).abs() < 1e-4);
            assert!((boxf.y + boxf.height * 0.5 - cy).abs() < 1e-4);
        }
    }

    #[test]
    fn toolbar_follows_dark_and_light_appearance_and_label_shows_snapped_pill() {
        let (pw, ph) = (800u32, 200u32);
        let selection = BoxF {
            x: 50.0,
            y: 40.0,
            width: 700.0,
            height: 100.0,
        };
        let mut fonts = Fonts::new();
        let mut render_mode = |dark: bool| {
            let mut out = vec![0u8; (pw * ph * 4) as usize];
            let mut ui = EditorUi {
                editing: true,
                dark,
                ..Default::default()
            };
            ui.toolbar_position = Some((20.0, 20.0));
            draw_toolbar(
                &mut out,
                (pw, ph),
                Transform::identity(),
                (pw, ph),
                selection,
                &ui,
                &mut fonts,
                None,
            )
            .unwrap();
            let px = &out[(46 * pw as usize + 35) * 4..];
            (px[0], px[1], px[2])
        };
        let dark_rgb = render_mode(true);
        let light_rgb = render_mode(false);
        assert!(dark_rgb.0 < 60 && dark_rgb.2 < 80, "dark={dark_rgb:?}");
        assert!(
            light_rgb.0 > 210 && light_rgb.1 > 215 && light_rgb.2 > 225,
            "light={light_rgb:?}"
        );

        let mut badge = vec![0u8; (200 * 60 * 4) as usize];
        let b = BoxF {
            x: 10.0,
            y: 10.0,
            width: 150.0,
            height: 26.0,
        };
        draw_label(
            &mut badge,
            (200, 60),
            Transform::identity(),
            b,
            "842 × 196 · 已吸附",
            &mut fonts,
            None,
            true,
            true,
        )
        .unwrap();
        let pill_px = &badge[(14 * 200 + 20) * 4..];
        assert!(
            pill_px[1] > pill_px[0] && pill_px[1] > 180,
            "snapped label should be mint green: {pill_px:?}"
        );
    }
}
