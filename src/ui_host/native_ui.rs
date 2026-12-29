//! 原生编辑器 HUD 宿主代理层与编辑器交互状态。
//!
//! 所有的工具栏、下拉菜单、选色器、选区手柄、标签、Tooltip、通知横幅与右键菜单
//! 的布局、命中测试与像素绘制均通过 [`LoadedHud`] 委托给当前主题的 `BabryHudV1` 外挂实现。
use crate::{
    config::{ToolSizeConfig, ToolsConfig},
    core::RectPx,
    font::Fonts,
    hud::LoadedHud,
    shm_image::ShmImage,
};
use std::{sync::OnceLock, time::Instant};
use svgtypes::{SimplePathSegment, SimplifyingPathParser};
use tiny_skia::{
    FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, PixmapMut, Stroke, Transform,
};

#[path = "native_icons.rs"]
mod icons;

type ColorValue = [u8; 4];
const WHITE: ColorValue = [255, 255, 255, 255];

/// 选区边框主色（浅蓝），跟随浅/深色主题。
pub fn selection_border(dark: bool) -> ColorValue {
    LoadedHud::default_builtin().selection_border(dark)
}

// 长截图主画布、缩略图和结果卡片共用的颜色。
pub(crate) const GRAPHITE_GREEN: ColorValue = [142, 204, 171, 255];
const GRAPHITE_TINT: ColorValue = [35, 54, 74, 255];

/// 不支持透明背景的贴图菜单使用的铺底色。
pub fn context_menu_background(hud: &LoadedHud, dark: bool) -> ColorValue {
    if hud.uses_graphite(dark) {
        [26, 28, 31, 255]
    } else if dark {
        [24, 31, 44, 255]
    } else {
        [244, 248, 254, 255]
    }
}

/// 供 `reading` 与 `overview` 二级卡片内部控件使用的浅/深色配色。
pub(in crate::native_ui) struct UiPalette {
    pub(in crate::native_ui) ink: ColorValue,
    pub(in crate::native_ui) muted: ColorValue,
    pub(in crate::native_ui) divider: ColorValue,
    pub(in crate::native_ui) active_ink: ColorValue,
    pub(in crate::native_ui) hover_bg: ColorValue,
    hover_muted: ColorValue,
    scrollbar: ColorValue,
    control: ColorValue,
    switch_off: ColorValue,
    error: ColorValue,
    pub(in crate::native_ui) snapped_top: ColorValue,
    pub(in crate::native_ui) snapped_bottom: ColorValue,
    pub(in crate::native_ui) snapped_text: ColorValue,
}

impl UiPalette {
    fn for_hud(hud: &LoadedHud, dark: bool) -> Self {
        if hud.uses_graphite(dark) {
            Self {
                ink: [224, 226, 230, 255],
                muted: [162, 168, 176, 255],
                hover_muted: [187, 193, 201, 255],
                divider: [255, 255, 255, 32],
                active_ink: [17, 39, 61, 255],
                hover_bg: [139, 182, 223, 30],
                scrollbar: [119, 127, 139, 255],
                switch_off: [102, 110, 121, 255],
                control: [37, 40, 45, 255],
                error: [243, 160, 134, 255],
                snapped_top: [142, 204, 171, 242],
                snapped_bottom: [120, 184, 151, 246],
                snapped_text: [17, 46, 35, 255],
            }
        } else if dark {
            Self {
                ink: [236, 242, 252, 255],
                muted: [154, 168, 192, 255],
                divider: [255, 255, 255, 32],
                active_ink: [12, 26, 46, 255],
                hover_bg: [144, 204, 255, 30],
                hover_muted: [154, 168, 192, 255],
                scrollbar: [255, 255, 255, 40],
                control: [255, 255, 255, 40],
                switch_off: [255, 255, 255, 40],
                error: [224, 92, 92, 255],
                snapped_top: [140, 230, 184, 242],
                snapped_bottom: [124, 222, 172, 246],
                snapped_text: [14, 42, 28, 255],
            }
        } else {
            Self {
                ink: [26, 36, 52, 255],
                muted: [94, 108, 130, 255],
                divider: [26, 44, 72, 30],
                active_ink: [12, 30, 56, 255],
                hover_bg: [56, 132, 224, 24],
                hover_muted: [94, 108, 130, 255],
                scrollbar: [26, 44, 72, 36],
                control: [26, 44, 72, 36],
                switch_off: [26, 44, 72, 36],
                error: [224, 92, 92, 255],
                snapped_top: [206, 248, 226, 246],
                snapped_bottom: [186, 240, 212, 248],
                snapped_text: [16, 62, 40, 255],
            }
        }
    }
}

#[path = "native_ui/overview.rs"]
pub mod overview;
#[path = "native_ui/picker.rs"]
pub mod picker;
#[path = "native_ui/reading.rs"]
pub mod reading;

#[derive(Clone, PartialEq, Eq)]
pub enum Popup {
    Hint(String),
    Reading(
        Instant,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        u64,
        Option<reading::Hit>,
    ),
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

    pub(in crate::native_ui) fn centered(self, size: f32) -> Self {
        Self {
            x: self.x + (self.width - size) / 2.0,
            y: self.y + (self.height - size) / 2.0,
            width: size,
            height: size,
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
            (8, e) if babry_hud_protocol::hud_effect_is_blur(e) => Some(Self::Blur),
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
    pub mosaic_strength: u32,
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
    /// 当前活跃的原生 HUD 插件（`BabryHudV1`）。
    pub hud: LoadedHud,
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
            mosaic_strength: tools.mosaic_strength.default,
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
            hud: LoadedHud::default_builtin(),
        }
    }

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

    pub fn set_tool_value(&mut self, slot: ToolSlot, value: u32) {
        let range = slot.range(&self.tools);
        self.tool_values[slot as usize] = range.clamp(value);
    }

    pub fn effect_is_blur(&self) -> bool {
        babry_hud_protocol::hud_effect_is_blur(self.effect)
    }

    pub fn effect_shape(&self) -> u8 {
        babry_hud_protocol::hud_effect_shape(self.effect)
    }

    pub fn active_strength(&self) -> u32 {
        if self.tool == 8 && !self.effect_is_blur() {
            self.mosaic_strength
        } else {
            self.strength
        }
    }

    pub fn strength_range(&self) -> ToolSizeConfig {
        if self.tool == 8 && !self.effect_is_blur() {
            self.tools.mosaic_strength
        } else {
            self.tools.blur_strength
        }
    }

    pub fn set_strength(&mut self, value: u32) {
        if self.tool == 8 && !self.effect_is_blur() {
            self.mosaic_strength = self.tools.mosaic_strength.clamp(value);
        } else {
            self.strength = self.tools.blur_strength.clamp(value);
        }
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

    pub fn toolbar(&self, screen: (u32, u32), selection: BoxF) -> BoxF {
        self.hud.toolbar_bounds(self, screen, selection)
    }

    pub fn menu_box(&self, screen: (u32, u32), selection: BoxF, menu: Menu) -> BoxF {
        self.hud.menu_bounds(self, screen, selection, menu)
    }

    pub fn hit(&self, screen: (u32, u32), selection: BoxF, p: (f64, f64)) -> Option<Action> {
        self.hud.hit_test(self, screen, selection, p)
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
    ) -> Option<(BoxF, String)> {
        self.hud.tooltip_query(self, screen, selection, fonts)
    }

    pub fn slider(&mut self, screen: (u32, u32), selection: BoxF, p: (f64, f64), strength: bool) {
        let value = self.hud.slider_value(self, screen, selection, p, strength);
        if strength {
            self.set_strength(value);
        } else {
            self.set_value(value);
        }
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

pub fn plane_transform(origin: (f32, f32), scale: f32) -> Transform {
    Transform::from_translate(-origin.0, -origin.1).post_scale(scale, scale)
}

pub const SHADOW_MARGIN: f32 = babry_hud_default::SHADOW_MARGIN;
pub const CONTEXT_ITEM: f32 = babry_hud_default::CONTEXT_ITEM;
pub const CONTEXT_WIDTH: f32 = babry_hud_default::CONTEXT_WIDTH;
pub const LONGSHOT_PANEL: (f32, f32) = (340.0, 44.0);

pub fn label_box(s: BoxF, text: &str, fonts: &mut Fonts, grid: f32) -> BoxF {
    LoadedHud::default_builtin().label_box(s, text, fonts, grid)
}

pub fn selection_label_box(
    s: BoxF,
    text: &str,
    fonts: &mut Fonts,
    ui: &EditorUi,
    screen: (u32, u32),
) -> BoxF {
    ui.hud.selection_label_box(ui, s, text, fonts, screen)
}

pub fn banner_box(screen: (u32, u32), text: &str, fonts: &mut Fonts, grid: f32) -> BoxF {
    LoadedHud::default_builtin().banner_box(screen, text, fonts, grid)
}

pub fn error_box(screen: (u32, u32), grid: f32) -> BoxF {
    LoadedHud::default_builtin().error_box(screen, grid)
}

pub fn handle_boxes(s: BoxF) -> [BoxF; 4] {
    LoadedHud::default_builtin().handle_boxes(s)
}

pub fn draw_handle(
    bytes: &mut [u8],
    size: (u32, u32),
    transform: Transform,
    b: BoxF,
    dark: bool,
) -> Result<(), String> {
    LoadedHud::default_builtin().draw_handle(bytes, size, transform, b, dark)
}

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
    LoadedHud::default_builtin().draw_label(
        bytes, size, transform, b, text, fonts, backdrop, dark, snapped,
    )
}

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
    LoadedHud::default_builtin().draw_notice(
        bytes, size, transform, b, message, kind, fonts, backdrop, dark,
    )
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
        return ui
            .hud
            .draw_tooltip(bytes, size, transform, b, &label, fonts, backdrop, ui.dark);
    }
    if let Some(panel) = &ui.ocr_result {
        panel.draw(bytes, size, transform, ui, fonts, backdrop)?;
    }
    Ok(())
}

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
    LoadedHud::default_builtin().draw_tooltip(bytes, size, transform, b, label, fonts, backdrop, dark)
}

pub fn context_menu_size(items: usize) -> (f32, f32) {
    LoadedHud::default_builtin().context_menu_size(items)
}

pub fn context_item_box(index: usize) -> BoxF {
    LoadedHud::default_builtin().context_item_box(index)
}

pub fn context_hit(items: usize, p: (f64, f64)) -> Option<usize> {
    LoadedHud::default_builtin().context_hit(items, p)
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
    LoadedHud::default_builtin().draw_context_menu(
        bytes, size, transform, origin, items, hover, danger, fonts, dark,
    )
}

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
    ui.hud
        .draw_toolbar(bytes, size, transform, logical, s, ui, fonts, backdrop)
}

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
    ui.hud
        .draw_menu(bytes, size, transform, logical, s, ui, fonts, backdrop)
}

// ---------------------------------------------------------------------------
// 供 `reading` 与 `overview` 二级卡片内部控件使用的局部光栅化辅助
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

pub(in crate::native_ui) struct Painter<'a> {
    pub(in crate::native_ui) pm: PixmapMut<'a>,
    transform: Transform,
}

impl Painter<'_> {
    fn fill(&mut self, path: &Path, p: &Paint<'_>) {
        self.pm
            .fill_path(path, p, FillRule::Winding, self.transform, None);
    }

    pub(in crate::native_ui) fn rect(&mut self, b: BoxF, r: f32, color: ColorValue) {
        if let Some(path) = rounded(b, r) {
            self.fill(&path, &paint(color));
        }
    }

    pub(in crate::native_ui) fn border(
        &mut self,
        b: BoxF,
        r: f32,
        color: ColorValue,
        width: f32,
    ) {
        if let Some(path) = rounded(b, r) {
            let stroke = Stroke {
                width,
                ..Stroke::default()
            };
            self.pm
                .stroke_path(&path, &paint(color), &stroke, self.transform, None);
        }
    }

    pub(in crate::native_ui) fn line(
        &mut self,
        a: (f32, f32),
        b: (f32, f32),
        color: ColorValue,
        width: f32,
    ) {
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

    pub(in crate::native_ui) fn text(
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

    pub(in crate::native_ui) fn icon(&mut self, name: &str, b: BoxF, color: ColorValue) {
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
}

pub(in crate::native_ui) fn painter<'a>(
    bytes: &'a mut [u8],
    size: (u32, u32),
    transform: Transform,
) -> Result<Painter<'a>, String> {
    let pm = PixmapMut::from_bytes(bytes, size.0, size.1).ok_or("绘制平面尺寸无效")?;
    Ok(Painter { pm, transform })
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
    use babry_hud_protocol::{
        BABRY_HUD_ABI_VERSION, BabryHudV1, HUD_ACTION_COPY, HudActionC, HudBackdropC, HudCanvasC,
        HudFontApiC, HudHsv, HudPointD, HudPointF, HudRectF, HudRgba, HudSizeF, HudSizeU,
        HudStateC, HudStrC,
    };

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
        let bar_without = without_ocr.toolbar(screen, selection);
        let bar_with = with_ocr.toolbar(screen, selection);
        assert!(bar_with.width > bar_without.width);

        let cy = f64::from(bar_with.y + 26.0);
        let hit_ocr = (0..bar_with.width as i32)
            .step_by(4)
            .any(|dx| with_ocr.hit(screen, selection, (f64::from(bar_with.x) + f64::from(dx), cy)) == Some(Action::Ocr));
        assert!(hit_ocr);
        let hit_without = (0..bar_without.width as i32)
            .step_by(4)
            .any(|dx| without_ocr.hit(screen, selection, (f64::from(bar_without.x) + f64::from(dx), cy)) == Some(Action::Ocr));
        assert!(!hit_without);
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
            let bar = ui.toolbar(screen, selection);
            assert_eq!(bar.height < 110.0 && bar.width > 800.0, wide);
            let mut track_hits = Vec::new();
            let y_row = bar.y + 68.;
            for dx in (0..bar.width as i32).step_by(2) {
                let px = f64::from(bar.x) + f64::from(dx);
                if ui.hit(screen, selection, (px, f64::from(y_row))) == Some(Action::Width) {
                    track_hits.push(px);
                }
            }
            assert!(!track_hits.is_empty());
            let min_x = *track_hits.first().unwrap();
            let max_x = *track_hits.last().unwrap();
            ui.slider(screen, selection, (min_x - 20.0, f64::from(y_row)), false);
            assert_eq!(ui.value(), ui.value_range().min);
            ui.slider(screen, selection, (max_x + 20.0, f64::from(y_row)), false);
            assert_eq!(ui.value(), ui.value_range().max);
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
            mosaic_strength: ToolSizeConfig::new(4, 48, 12),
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

        // Mosaic & blur strength are stored and clamped independently when tool == 8.
        ui.tool = 8;
        ui.effect = babry_hud_protocol::hud_effect_pack(false, babry_hud_protocol::HUD_EFFECT_SHAPE_RECT);
        assert_eq!(ui.active_strength(), 12);
        ui.set_strength(99);
        assert_eq!(ui.mosaic_strength, 48);
        assert_eq!(ui.strength, 2);
        ui.effect = babry_hud_protocol::hud_effect_pack(true, babry_hud_protocol::HUD_EFFECT_SHAPE_ELLIPSE);
        assert_eq!(ui.active_strength(), 2);
        ui.set_strength(25);
        assert_eq!(ui.strength, 25);
        assert_eq!(ui.mosaic_strength, 48);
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
    fn default_theme_swatches_match_the_editor_for_both_appearances() {
        assert_eq!(QUICK_COLORS, babry_hud_default::QUICK_COLORS);
        assert_eq!(SWATCHES, babry_hud_default::color_paint::SWATCHES);
        let hud = LoadedHud::default_builtin();
        assert!(hud.uses_graphite(true));
        assert!(!hud.uses_graphite(false));
        assert_eq!(hud.selection_border(true), [139, 182, 223, 255]);
        assert_eq!(hud.selection_border(false), [68, 152, 238, 255]);
        assert_eq!(context_menu_background(&hud, true), [26, 28, 31, 255]);
        assert_eq!(context_menu_background(&hud, false), [244, 248, 254, 255]);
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

    #[test]
    fn custom_hud_vtable_replaces_geometry_hit_test_and_pixels() {
        extern "C" fn flat_shadow() -> f32 {
            0.0
        }
        extern "C" fn flat_no_backdrop() -> bool {
            false
        }
        extern "C" fn flat_border(dark: bool) -> HudRgba {
            if dark {
                HudRgba::from_array([255, 80, 0, 255])
            } else {
                HudRgba::from_array([0, 120, 255, 255])
            }
        }
        extern "C" fn flat_handles(s: HudRectF, out: *mut HudRectF) {
            let def = babry_hud_default::DEFAULT_HUD_V1.handle_boxes;
            def(s, out);
        }
        extern "C" fn flat_toolbar(
            _s: *const HudStateC,
            _scr: HudSizeU,
            _sel: HudRectF,
        ) -> HudRectF {
            HudRectF {
                x: 40.0,
                y: 40.0,
                width: 120.0,
                height: 36.0,
            }
        }
        extern "C" fn flat_hit(
            _s: *const HudStateC,
            _scr: HudSizeU,
            _sel: HudRectF,
            p: HudPointD,
            out: *mut HudActionC,
        ) -> bool {
            if p.x >= 40.0 && p.x < 160.0 && p.y >= 40.0 && p.y < 76.0 {
                unsafe {
                    *out = HudActionC {
                        kind: HUD_ACTION_COPY,
                        subkind: 0,
                        _pad: [0; 2],
                        u32_arg: 0,
                        color_arg: HudRgba::default(),
                    };
                }
                true
            } else {
                false
            }
        }
        extern "C" fn flat_draw_toolbar(
            canvas: *mut HudCanvasC,
            _logical: HudSizeU,
            _s: HudRectF,
            _state: *const HudStateC,
            _fonts: *const HudFontApiC,
            backdrop: *const HudBackdropC,
        ) -> bool {
            let b = unsafe { &*backdrop };
            assert_eq!(b.kind, 0);
            let c = unsafe { &mut *canvas };
            let slice = unsafe { std::slice::from_raw_parts_mut(c.data, c.len) };
            for px in slice.chunks_exact_mut(4) {
                px.copy_from_slice(&[20, 220, 90, 255]);
            }
            true
        }
        extern "C" fn stub_adjust(
            _s: *const HudStateC,
            _b: HudRectF,
            _t: u8,
            _p: HudPointD,
            _hsv: *mut HudHsv,
            _col: *mut HudRgba,
        ) {
        }
        extern "C" fn stub_tooltip(
            _s: *const HudStateC,
            _scr: HudSizeU,
            _sel: HudRectF,
            _f: *const HudFontApiC,
            _ob: *mut HudRectF,
            _buf: *mut u8,
            _cap: usize,
            _len: *mut usize,
        ) -> bool {
            false
        }
        extern "C" fn stub_menu_bounds(
            _s: *const HudStateC,
            _scr: HudSizeU,
            _sel: HudRectF,
            _m: u8,
        ) -> HudRectF {
            HudRectF::default()
        }
        extern "C" fn stub_slider(
            _s: *const HudStateC,
            _scr: HudSizeU,
            _sel: HudRectF,
            _p: HudPointD,
            _str: bool,
        ) -> u32 {
            1
        }
        extern "C" fn stub_label_box(
            s: HudRectF,
            t: HudStrC,
            f: *const HudFontApiC,
            g: f32,
        ) -> HudRectF {
            (babry_hud_default::DEFAULT_HUD_V1.label_box)(s, t, f, g)
        }
        extern "C" fn stub_sel_label(
            s: *const HudStateC,
            sel: HudRectF,
            t: HudStrC,
            f: *const HudFontApiC,
            scr: HudSizeU,
        ) -> HudRectF {
            (babry_hud_default::DEFAULT_HUD_V1.selection_label_box)(s, sel, t, f, scr)
        }
        extern "C" fn stub_banner(
            scr: HudSizeU,
            t: HudStrC,
            f: *const HudFontApiC,
            g: f32,
        ) -> HudRectF {
            (babry_hud_default::DEFAULT_HUD_V1.banner_box)(scr, t, f, g)
        }
        extern "C" fn stub_error(scr: HudSizeU, g: f32) -> HudRectF {
            (babry_hud_default::DEFAULT_HUD_V1.error_box)(scr, g)
        }
        extern "C" fn stub_ctx_size(n: usize) -> HudSizeF {
            (babry_hud_default::DEFAULT_HUD_V1.context_menu_size)(n)
        }
        extern "C" fn stub_ctx_box(i: usize) -> HudRectF {
            (babry_hud_default::DEFAULT_HUD_V1.context_item_box)(i)
        }
        extern "C" fn stub_ctx_hit(n: usize, p: HudPointD) -> usize {
            (babry_hud_default::DEFAULT_HUD_V1.context_hit)(n, p)
        }
        extern "C" fn stub_draw_true_5(
            _c: *mut HudCanvasC,
            _b: HudRectF,
            _r: f32,
            _d: bool,
            _bg: *const HudBackdropC,
        ) -> bool {
            true
        }
        extern "C" fn stub_draw_handle(_c: *mut HudCanvasC, _b: HudRectF, _d: bool) -> bool {
            true
        }
        extern "C" fn stub_draw_label(
            _c: *mut HudCanvasC,
            _b: HudRectF,
            _t: HudStrC,
            _f: *const HudFontApiC,
            _bg: *const HudBackdropC,
            _d: bool,
            _sn: bool,
        ) -> bool {
            true
        }
        extern "C" fn stub_draw_notice(
            _c: *mut HudCanvasC,
            _b: HudRectF,
            _m: HudStrC,
            _k: u8,
            _f: *const HudFontApiC,
            _bg: *const HudBackdropC,
            _d: bool,
        ) -> bool {
            true
        }
        extern "C" fn stub_draw_tooltip(
            _c: *mut HudCanvasC,
            _b: HudRectF,
            _l: HudStrC,
            _f: *const HudFontApiC,
            _bg: *const HudBackdropC,
            _d: bool,
        ) -> bool {
            true
        }
        extern "C" fn stub_draw_ctx(
            _c: *mut HudCanvasC,
            _o: HudPointF,
            _ip: *const HudStrC,
            _il: usize,
            _hi: usize,
            _di: usize,
            _f: *const HudFontApiC,
            _d: bool,
        ) -> bool {
            true
        }
        extern "C" fn stub_draw_menu(
            _c: *mut HudCanvasC,
            _l: HudSizeU,
            _s: HudRectF,
            _st: *const HudStateC,
            _f: *const HudFontApiC,
            _bg: *const HudBackdropC,
        ) -> bool {
            true
        }

        static FLAT_HUD: BabryHudV1 = BabryHudV1 {
            abi_version: BABRY_HUD_ABI_VERSION,
            id: HudStrC::from_str("flat-test"),
            name: HudStrC::from_str("Flat Test"),
            shadow_margin: flat_shadow,
            needs_backdrop: flat_no_backdrop,
            selection_border: flat_border,
            handle_boxes: flat_handles,
            toolbar_bounds: flat_toolbar,
            menu_bounds: stub_menu_bounds,
            hit_test: flat_hit,
            slider_value: stub_slider,
            adjust_color: stub_adjust,
            tooltip_query: stub_tooltip,
            label_box: stub_label_box,
            selection_label_box: stub_sel_label,
            banner_box: stub_banner,
            error_box: stub_error,
            context_menu_size: stub_ctx_size,
            context_item_box: stub_ctx_box,
            context_hit: stub_ctx_hit,
            draw_panel: stub_draw_true_5,
            draw_handle: stub_draw_handle,
            draw_label: stub_draw_label,
            draw_notice: stub_draw_notice,
            draw_tooltip: stub_draw_tooltip,
            draw_context_menu: stub_draw_ctx,
            draw_toolbar: flat_draw_toolbar,
            draw_menu: stub_draw_menu,
        };

        let ui = EditorUi {
            editing: true,
            hud: LoadedHud::from_static(&FLAT_HUD),
            ..Default::default()
        };
        assert_eq!(ui.hud.id(), "flat-test");
        assert!(!ui.hud.uses_graphite(true));
        assert_eq!(context_menu_background(&ui.hud, true), [24, 31, 44, 255]);
        assert_eq!(ui.hud.shadow_margin(), 0.0);
        assert!(!ui.hud.needs_backdrop());
        assert_eq!(ui.hud.selection_border(true), [255, 80, 0, 255]);
        assert_eq!(
            ui.toolbar((1920, 1080), BoxF::default()),
            BoxF {
                x: 40.0,
                y: 40.0,
                width: 120.0,
                height: 36.0
            }
        );
        assert_eq!(
            ui.hit((1920, 1080), BoxF::default(), (60.0, 50.0)),
            Some(Action::Copy)
        );
        let mut frame = vec![0u8; 200 * 100 * 4];
        let mut fonts = Fonts::new();
        draw_toolbar(
            &mut frame,
            (200, 100),
            Transform::identity(),
            (200, 100),
            BoxF::default(),
            &ui,
            &mut fonts,
            None,
        )
        .unwrap();
        assert_eq!(&frame[..4], &[20, 220, 90, 255]);
    }
}
