//! Babry 原生截图 HUD C-ABI 插件协议（v1）。
//!
//! 任何语言编写的动态库（`.so`）只要导出 `babry_hud_v1` 符号并返回静态生命周期的
//! [`BabryHudV1`] 函数表指针，即可在运行时完整接管截图工具栏、下拉菜单、选色器、
//! 选区边框/角点手柄、尺寸标签、Tooltip、横幅通知与贴图右键菜单的布局、命中测试与像素绘制。
#![deny(improper_ctypes_definitions)]

use core::ffi::c_void;

/// 当前 HUD C-ABI 协议版本。
pub const BABRY_HUD_ABI_VERSION: u32 = 1;

/// 动态库必须导出的入口符号名称（含结尾 NUL，可直接传给 `dlsym` / `libloading`）。
pub const BABRY_HUD_SYMBOL: &[u8] = b"babry_hud_v1\0";

/// 下拉菜单编号。
pub const HUD_MENU_NONE: u8 = 0;
pub const HUD_MENU_SHAPES: u8 = 1;
pub const HUD_MENU_EFFECTS: u8 = 2;
pub const HUD_MENU_COLORS: u8 = 3;

/// 效果类型与绘制形态编码（复用 `HudStateC::effect: u8`，保持 ABI v1 布局不变）。
pub const HUD_EFFECT_MOSAIC: u8 = 0;
pub const HUD_EFFECT_BLUR: u8 = 1;
pub const HUD_EFFECT_SHAPE_BRUSH: u8 = 0;
pub const HUD_EFFECT_SHAPE_RECT: u8 = 1;
pub const HUD_EFFECT_SHAPE_SQUARE: u8 = 2;
pub const HUD_EFFECT_SHAPE_CIRCLE: u8 = 3;
pub const HUD_EFFECT_SHAPE_ELLIPSE: u8 = 4;
/// 设置于 `HUD_ACTION_EFFECT.u32_arg` 第 7 位时，仅切换效果类型并保持下拉菜单打开。
pub const HUD_EFFECT_KEEP_MENU: u8 = 0x80;

pub const fn hud_effect_pack(blur: bool, shape: u8) -> u8 {
    ((shape & 0x07) << 4) | (blur as u8)
}

pub const fn hud_effect_is_blur(effect: u8) -> bool {
    (effect & 1) != 0
}

pub const fn hud_effect_shape(effect: u8) -> u8 {
    (effect >> 4) & 0x07
}

/// 横幅通知等级。
pub const HUD_NOTICE_INFO: u8 = 0;
pub const HUD_NOTICE_SUCCESS: u8 = 1;
pub const HUD_NOTICE_ERROR: u8 = 2;

/// 选色器输入字段编号。
pub const HUD_FIELD_NONE: u8 = 0;
pub const HUD_FIELD_HEX: u8 = 1;
pub const HUD_FIELD_OPACITY: u8 = 2;

/// 选色器拖动轨道编号。
pub const HUD_TRACK_SV: u8 = 0;
pub const HUD_TRACK_HUE: u8 = 1;
pub const HUD_TRACK_ALPHA: u8 = 2;

/// 选色器内部命中部件编号。
pub const HUD_PICK_TAB: u8 = 0;
pub const HUD_PICK_SAMPLE: u8 = 1;
pub const HUD_PICK_SWATCH: u8 = 2;
pub const HUD_PICK_RECENT: u8 = 3;
pub const HUD_PICK_ADJUST: u8 = 4;
pub const HUD_PICK_INPUT: u8 = 5;
pub const HUD_PICK_COPY: u8 = 6;
pub const HUD_PICK_BACKGROUND: u8 = 7;

/// HUD 交互动作编号。
pub const HUD_ACTION_NONE: u8 = 0;
pub const HUD_ACTION_TOOL: u8 = 1;
pub const HUD_ACTION_OPEN: u8 = 2;
pub const HUD_ACTION_SHAPE: u8 = 3;
pub const HUD_ACTION_EFFECT: u8 = 4;
pub const HUD_ACTION_COLOR: u8 = 5;
pub const HUD_ACTION_PICKER: u8 = 6;
pub const HUD_ACTION_PRESET: u8 = 7;
pub const HUD_ACTION_UNDO: u8 = 8;
pub const HUD_ACTION_REDO: u8 = 9;
pub const HUD_ACTION_OCR: u8 = 10;
pub const HUD_ACTION_PIN: u8 = 11;
pub const HUD_ACTION_SAVE: u8 = 12;
pub const HUD_ACTION_CANCEL: u8 = 13;
pub const HUD_ACTION_COPY: u8 = 14;
pub const HUD_ACTION_LONGSHOT: u8 = 15;
pub const HUD_ACTION_GRIP: u8 = 16;
pub const HUD_ACTION_WIDTH: u8 = 17;
pub const HUD_ACTION_NUMBER: u8 = 18;
pub const HUD_ACTION_STRENGTH: u8 = 19;
pub const HUD_ACTION_STRENGTH_NUMBER: u8 = 20;
pub const HUD_ACTION_BLANK: u8 = 21;
pub const HUD_ACTION_DISMISS: u8 = 22;

/// 背景采样来源类型。
pub const HUD_BACKDROP_NONE: u8 = 0;
pub const HUD_BACKDROP_SHM_BGRA: u8 = 1;
pub const HUD_BACKDROP_LIVE_FRAME: u8 = 2;

/// 字形轮廓路径命令。
pub const HUD_VERB_MOVE_TO: u8 = 0;
pub const HUD_VERB_LINE_TO: u8 = 1;
pub const HUD_VERB_QUAD_TO: u8 = 2;
pub const HUD_VERB_CUBIC_TO: u8 = 3;
pub const HUD_VERB_CLOSE: u8 = 4;

/// C-ABI 只读 UTF-8 字符串切片。
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HudStrC {
    pub ptr: *const u8,
    pub len: usize,
}

// SAFETY: 仅在静态常量（如 `BabryHudV1` 描述表）中持有只读静态字节指针，或由调用栈临时借用。
unsafe impl Sync for HudStrC {}
unsafe impl Send for HudStrC {}

impl Default for HudStrC {
    fn default() -> Self {
        Self::from_str("")
    }
}

impl HudStrC {
    pub const fn from_str(s: &str) -> Self {
        Self {
            ptr: s.as_ptr(),
            len: s.len(),
        }
    }

    /// # Safety
    /// 调用方必须保证 `ptr..ptr + len` 在返回引用生命周期内有效且为合法 UTF-8。
    pub unsafe fn as_str<'a>(self) -> &'a str {
        if self.len == 0 || self.ptr.is_null() {
            return "";
        }
        let bytes = unsafe { core::slice::from_raw_parts(self.ptr, self.len) };
        core::str::from_utf8(bytes).unwrap_or("")
    }
}

/// 8 位直通 RGBA 颜色。
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HudRgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl HudRgba {
    pub const fn from_array(c: [u8; 4]) -> Self {
        Self {
            r: c[0],
            g: c[1],
            b: c[2],
            a: c[3],
        }
    }

    pub const fn to_array(self) -> [u8; 4] {
        [self.r, self.g, self.b, self.a]
    }
}

/// HSV 颜色分量（`h` 为 `0..360`，`s`/`v` 为 `0..=1`）。
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HudHsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl HudHsv {
    pub const fn from_array(hsv: [f32; 3]) -> Self {
        Self {
            h: hsv[0],
            s: hsv[1],
            v: hsv[2],
        }
    }

    pub const fn to_array(self) -> [f32; 3] {
        [self.h, self.s, self.v]
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HudSizeU {
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HudPointF {
    pub x: f32,
    pub y: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HudPointD {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HudSizeF {
    pub width: f32,
    pub height: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HudRectF {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl HudRectF {
    pub fn contains(self, p: (f64, f64)) -> bool {
        p.0 >= f64::from(self.x)
            && p.0 < f64::from(self.x + self.width)
            && p.1 >= f64::from(self.y)
            && p.1 < f64::from(self.y + self.height)
    }

    pub fn inset(self, padding: f32) -> Self {
        Self {
            x: self.x + padding,
            y: self.y + padding,
            width: (self.width - padding * 2.0).max(0.0),
            height: (self.height - padding * 2.0).max(0.0),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HudToolRangeC {
    pub min: u32,
    pub max: u32,
    pub default_val: u32,
}

/// 控件命中结果。
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HudActionC {
    pub kind: u8,
    pub subkind: u8,
    pub _pad: [u8; 2],
    pub u32_arg: u32,
    pub color_arg: HudRgba,
}

/// 宿主传给 HUD 插件的只读编辑器状态快照。
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HudStateC {
    pub editing: bool,
    pub dark: bool,
    pub tool: u8,
    pub shape: u8,
    /// 低位 `bit 0` 表示效果类型（`0 = 马赛克`, `1 = 高斯模糊`），
    /// `bits 4..=6` 表示绘制形态（`0 = 画笔`, `1 = 矩形`, `2 = 方形`, `3 = 圆形`, `4 = 椭圆`）。
    pub effect: u8,
    pub menu: u8,
    pub ocr_enabled: bool,
    pub ocr_busy: bool,
    pub longshot: bool,
    /// `0 = None`, `1 = Some(false)`, `2 = Some(true)`。
    pub trim_state: u8,
    pub has_toolbar_position: bool,
    /// `0 = None`, `1 = 粗细/字号输入`, `2 = 模糊强度输入`。
    pub number_input_active: u8,
    pub toolbar_position: HudPointF,
    pub grid: f32,
    pub color: HudRgba,
    pub tool_ranges: [HudToolRangeC; 12],
    pub tool_values: [u32; 12],
    /// 当前活跃效果的强度范围（马赛克为块大小 px，高斯模糊为模糊强度）。
    pub blur_strength_range: HudToolRangeC,
    /// 当前活跃效果的强度数值（马赛克为块大小 px，高斯模糊为模糊强度）。
    pub strength: u32,
    pub next_number: u32,
    pub pointer: HudPointD,
    pub pressed: HudActionC,
    pub number_input_text: HudStrC,
    pub picker_custom: bool,
    pub picker_sampling: bool,
    pub picker_input_field: u8,
    pub _pad: u8,
    pub picker_input_text: HudStrC,
    pub picker_recent_ptr: *const HudRgba,
    pub picker_recent_len: usize,
    pub picker_hsv: HudHsv,
}

/// 预乘 RGBA8888 像素画布及逻辑坐标到物理缓冲区的仿射变换。
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HudCanvasC {
    pub data: *mut u8,
    pub len: usize,
    pub width: u32,
    pub height: u32,
    pub sx: f32,
    pub kx: f32,
    pub ky: f32,
    pub sy: f32,
    pub tx: f32,
    pub ty: f32,
}

/// 可选背景图像（供磨砂玻璃/透明材质插件采样）。
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HudBackdropC {
    pub kind: u8,
    pub _pad: [u8; 3],
    /// `HUD_BACKDROP_SHM_BGRA` 时指向小端 BGRA 原始截图内存；其余类型为空指针。
    pub data: *const u8,
    pub len: usize,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub sel_x: i32,
    pub sel_y: i32,
    pub sel_w: u32,
    pub sel_h: u32,
    pub physical_w: u32,
    pub physical_h: u32,
    pub logical_w: u32,
    pub logical_h: u32,
}

impl Default for HudBackdropC {
    fn default() -> Self {
        Self::none()
    }
}

impl HudBackdropC {
    pub const fn none() -> Self {
        Self {
            kind: HUD_BACKDROP_NONE,
            _pad: [0; 3],
            data: core::ptr::null(),
            len: 0,
            width: 0,
            height: 0,
            stride: 0,
            sel_x: 0,
            sel_y: 0,
            sel_w: 0,
            sel_h: 0,
            physical_w: 0,
            physical_h: 0,
            logical_w: 0,
            logical_h: 0,
        }
    }
}

/// 矢量字形路径命令。
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HudPathVerbC {
    pub verb: u8,
    pub _pad: [u8; 3],
    pub points: [f32; 6],
}

/// 文字排版测量结果。
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct HudTextMetricsC {
    pub width: f32,
    pub height: f32,
    pub caret_x: f32,
    pub caret_y: f32,
}

/// 单个字形轮廓回调。
pub type HudGlyphSinkFn =
    extern "C" fn(user_data: *mut c_void, verbs: *const HudPathVerbC, verbs_len: usize);

/// 宿主提供的字体测量与轮廓提取回调（自动遵循用户 `[font]` 中英文字体配置）。
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HudFontApiC {
    pub ctx: *mut c_void,
    pub measure:
        extern "C" fn(ctx: *mut c_void, text: HudStrC, size: f32, wrap: f32) -> HudTextMetricsC,
    pub outline: extern "C" fn(
        ctx: *mut c_void,
        text: HudStrC,
        x: f32,
        y: f32,
        size: f32,
        wrap: f32,
        sink: HudGlyphSinkFn,
        sink_user_data: *mut c_void,
    ) -> HudSizeF,
}

/// Babry 截图原生 HUD v1 插件虚表。
#[repr(C)]
pub struct BabryHudV1 {
    pub abi_version: u32,
    pub id: HudStrC,
    pub name: HudStrC,

    /// 面板外扩的阴影透明逻辑像素边距；无阴影锐利主题可返回 `0.0`。
    pub shadow_margin: extern "C" fn() -> f32,
    /// 插件是否需要采样底层背景（如磨砂玻璃模糊）；不透明主题返回 `false` 可跳过背景采样。
    pub needs_backdrop: extern "C" fn() -> bool,
    /// 选区主边框颜色（直通 RGBA）。
    pub selection_border: extern "C" fn(dark: bool) -> HudRgba,
    /// 计算四个选区角点手柄的逻辑矩形（写入 `out_four` 指向的 4 个元素）。
    pub handle_boxes: extern "C" fn(selection: HudRectF, out_four: *mut HudRectF),

    /// 计算主工具栏逻辑边界（不含 `shadow_margin`）。
    pub toolbar_bounds:
        extern "C" fn(state: *const HudStateC, screen: HudSizeU, selection: HudRectF) -> HudRectF,
    /// 计算指定下拉菜单（`HUD_MENU_*`）逻辑边界（不含 `shadow_margin`）。
    pub menu_bounds: extern "C" fn(
        state: *const HudStateC,
        screen: HudSizeU,
        selection: HudRectF,
        menu: u8,
    ) -> HudRectF,
    /// 命中测试：若点落在工具栏或菜单区域内，写入 `out_action` 并返回 `true`。
    pub hit_test: extern "C" fn(
        state: *const HudStateC,
        screen: HudSizeU,
        selection: HudRectF,
        point: HudPointD,
        out_action: *mut HudActionC,
    ) -> bool,
    /// 拖动粗细/字号（`strength == false`）或模糊强度（`strength == true`）滑块后返回新数值。
    pub slider_value: extern "C" fn(
        state: *const HudStateC,
        screen: HudSizeU,
        selection: HudRectF,
        point: HudPointD,
        strength: bool,
    ) -> u32,
    /// 在选色器内拖动轨道（`HUD_TRACK_*`）后更新 HSV 与 RGBA。
    pub adjust_color: extern "C" fn(
        state: *const HudStateC,
        menu_bounds: HudRectF,
        track: u8,
        point: HudPointD,
        out_hsv: *mut HudHsv,
        out_color: *mut HudRgba,
    ),
    /// 查询悬停 Tooltip 的位置与 UTF-8 文本；若当前无 Tooltip 则返回 `false`。
    /// 文本写入 `out_text_buf[..out_text_cap]`，实际字节长度写入 `out_text_len`。
    pub tooltip_query: extern "C" fn(
        state: *const HudStateC,
        screen: HudSizeU,
        selection: HudRectF,
        fonts: *const HudFontApiC,
        out_bounds: *mut HudRectF,
        out_text_buf: *mut u8,
        out_text_cap: usize,
        out_text_len: *mut usize,
    ) -> bool,

    /// 计算简单尺寸标签（长截图录制中等无避让场景）逻辑边界。
    pub label_box: extern "C" fn(
        selection: HudRectF,
        text: HudStrC,
        fonts: *const HudFontApiC,
        grid: f32,
    ) -> HudRectF,
    /// 计算带屏幕边缘与工具栏避让的选区尺寸标签逻辑边界。
    pub selection_label_box: extern "C" fn(
        state: *const HudStateC,
        selection: HudRectF,
        text: HudStrC,
        fonts: *const HudFontApiC,
        screen: HudSizeU,
    ) -> HudRectF,
    /// 计算顶部提示/错误横幅逻辑边界。
    pub banner_box: extern "C" fn(
        screen: HudSizeU,
        text: HudStrC,
        fonts: *const HudFontApiC,
        grid: f32,
    ) -> HudRectF,
    /// 计算固定宽度错误横幅逻辑边界。
    pub error_box: extern "C" fn(screen: HudSizeU, grid: f32) -> HudRectF,

    /// 贴图右键菜单整体逻辑宽高（不含 `shadow_margin`）。
    pub context_menu_size: extern "C" fn(items: usize) -> HudSizeF,
    /// 贴图右键菜单第 `index` 项相对菜单左上角的逻辑矩形。
    pub context_item_box: extern "C" fn(index: usize) -> HudRectF,
    /// 贴图右键菜单命中测试；未命中任何条目时返回 `usize::MAX`。
    pub context_hit: extern "C" fn(items: usize, point: HudPointD) -> usize,

    /// 绘制通用浮层面板底板（供 OCR 结果框、长截图预览框等宿主二级浮层复用当前主题材质）。
    pub draw_panel: extern "C" fn(
        canvas: *mut HudCanvasC,
        bounds: HudRectF,
        radius: f32,
        dark: bool,
        backdrop: *const HudBackdropC,
    ) -> bool,
    /// 绘制单个选区角点手柄。
    pub draw_handle:
        extern "C" fn(canvas: *mut HudCanvasC, bounds: HudRectF, dark: bool) -> bool,
    /// 绘制选区尺寸/吸附状态标签。
    pub draw_label: extern "C" fn(
        canvas: *mut HudCanvasC,
        bounds: HudRectF,
        text: HudStrC,
        fonts: *const HudFontApiC,
        backdrop: *const HudBackdropC,
        dark: bool,
        snapped: bool,
    ) -> bool,
    /// 绘制顶部提示/错误横幅。
    pub draw_notice: extern "C" fn(
        canvas: *mut HudCanvasC,
        bounds: HudRectF,
        message: HudStrC,
        kind: u8,
        fonts: *const HudFontApiC,
        backdrop: *const HudBackdropC,
        dark: bool,
    ) -> bool,
    /// 绘制悬停 Tooltip。
    pub draw_tooltip: extern "C" fn(
        canvas: *mut HudCanvasC,
        bounds: HudRectF,
        label: HudStrC,
        fonts: *const HudFontApiC,
        backdrop: *const HudBackdropC,
        dark: bool,
    ) -> bool,
    /// 绘制贴图右键菜单。
    pub draw_context_menu: extern "C" fn(
        canvas: *mut HudCanvasC,
        origin: HudPointF,
        items_ptr: *const HudStrC,
        items_len: usize,
        hover_index: usize,
        danger_index: usize,
        fonts: *const HudFontApiC,
        dark: bool,
    ) -> bool,
    /// 绘制主工具栏。
    pub draw_toolbar: extern "C" fn(
        canvas: *mut HudCanvasC,
        logical: HudSizeU,
        selection: HudRectF,
        state: *const HudStateC,
        fonts: *const HudFontApiC,
        backdrop: *const HudBackdropC,
    ) -> bool,
    /// 绘制当前打开的下拉菜单（形状、效果或选色器）。
    pub draw_menu: extern "C" fn(
        canvas: *mut HudCanvasC,
        logical: HudSizeU,
        selection: HudRectF,
        state: *const HudStateC,
        fonts: *const HudFontApiC,
        backdrop: *const HudBackdropC,
    ) -> bool,
}

// SAFETY: `BabryHudV1` 仅包含函数指针与静态 `HudStrC` 元数据。
unsafe impl Sync for BabryHudV1 {}
unsafe impl Send for BabryHudV1 {}

/// `.so` 动态库导出的入口函数签名：`extern "C" fn babry_hud_v1() -> *const BabryHudV1`。
pub type BabryHudEntryFn = unsafe extern "C" fn() -> *const BabryHudV1;
