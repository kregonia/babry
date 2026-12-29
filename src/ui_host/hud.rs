//! 运行时 HUD 插件加载器与 C-ABI 宿主桥接。
//!
//! 根据 `[gui].theme` 从主题目录加载 `libbabry_hud.so`（`babry_hud_v1`）；
//! 当未找到外挂文件或版本不兼容时，自动回退到内置的 [`DEFAULT_HUD_V1`]。
use crate::{
    font::Fonts,
    native_ui::{Action, Backdrop, BoxF, EditorUi, Menu, NoticeKind, Pick, Track},
};
use babry_hud_default::DEFAULT_HUD_V1;
use babry_hud_protocol::{
    BABRY_HUD_ABI_VERSION, BABRY_HUD_SYMBOL, BabryHudEntryFn, BabryHudV1, HUD_ACTION_BLANK,
    HUD_ACTION_CANCEL, HUD_ACTION_COLOR, HUD_ACTION_COPY, HUD_ACTION_DISMISS, HUD_ACTION_EFFECT,
    HUD_ACTION_GRIP, HUD_ACTION_LONGSHOT, HUD_ACTION_NONE, HUD_ACTION_NUMBER, HUD_ACTION_OCR,
    HUD_ACTION_OPEN, HUD_ACTION_PICKER, HUD_ACTION_PIN, HUD_ACTION_PRESET, HUD_ACTION_REDO,
    HUD_ACTION_SAVE,
    HUD_ACTION_SHAPE, HUD_ACTION_STRENGTH, HUD_ACTION_STRENGTH_NUMBER, HUD_ACTION_TOOL,
    HUD_ACTION_UNDO, HUD_ACTION_WIDTH, HUD_BACKDROP_LIVE_FRAME, HUD_BACKDROP_SHM_BGRA,
    HUD_FIELD_HEX, HUD_FIELD_NONE, HUD_FIELD_OPACITY, HUD_MENU_COLORS, HUD_MENU_EFFECTS,
    HUD_MENU_NONE, HUD_MENU_SHAPES, HUD_NOTICE_ERROR, HUD_NOTICE_INFO, HUD_NOTICE_SUCCESS,
    HUD_PICK_ADJUST, HUD_PICK_BACKGROUND, HUD_PICK_COPY, HUD_PICK_INPUT, HUD_PICK_RECENT,
    HUD_PICK_SAMPLE, HUD_PICK_SWATCH, HUD_PICK_TAB, HUD_TRACK_ALPHA, HUD_TRACK_HUE, HUD_TRACK_SV,
    HUD_VERB_CLOSE, HUD_VERB_CUBIC_TO, HUD_VERB_LINE_TO, HUD_VERB_MOVE_TO, HUD_VERB_QUAD_TO,
    HudActionC, HudBackdropC, HudCanvasC, HudFontApiC, HudGlyphSinkFn, HudHsv, HudPathVerbC,
    HudPointD, HudPointF, HudRectF, HudRgba, HudSizeF, HudSizeU, HudStateC, HudStrC,
    HudTextMetricsC, HudToolRangeC,
};
use core::ffi::c_void;
use std::{path::Path, sync::Arc};
use tiny_skia::{PathSegment, Transform};

struct HudInner {
    // 必须保留 Library 句柄直到所有使用该虚表的对象释放。
    _lib: Option<libloading::Library>,
    vtable: *const BabryHudV1,
    id: String,
    name: String,
    graphite: bool,
}

// SAFETY: `BabryHudV1` 仅包含函数指针与静态描述字符串；动态库句柄随 `HudInner` 共同保活。
unsafe impl Send for HudInner {}
unsafe impl Sync for HudInner {}

#[derive(Clone)]
pub struct LoadedHud(Arc<HudInner>);

impl Default for LoadedHud {
    fn default() -> Self {
        Self::default_builtin()
    }
}

impl std::fmt::Debug for LoadedHud {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadedHud")
            .field("id", &self.0.id)
            .field("name", &self.0.name)
            .finish()
    }
}

impl LoadedHud {
    pub fn default_builtin() -> Self {
        Self::from_static(&DEFAULT_HUD_V1)
    }

    pub fn from_static(vtable: &'static BabryHudV1) -> Self {
        let id = unsafe { vtable.id.as_str() }.to_string();
        let name = unsafe { vtable.name.as_str() }.to_string();
        Self(Arc::new(HudInner {
            _lib: None,
            graphite: std::ptr::eq(vtable, &DEFAULT_HUD_V1),
            vtable,
            id,
            name,
        }))
    }

    pub fn from_system_config() -> Self {
        let theme_id = crate::config::resolve_theme_id().unwrap_or_else(|e| {
            eprintln!("babry: 读取主题配置失败 ({e})，回退到默认主题");
            crate::theme::DEFAULT_THEME_ID.into()
        });
        Self::load(&theme_id)
    }

    pub fn load(theme_id: &str) -> Self {
        let info = crate::theme::find_theme(theme_id).or_else(|| {
            if theme_id != crate::theme::DEFAULT_THEME_ID {
                eprintln!("babry: 未找到主题 {theme_id:?}，回退到默认主题");
                crate::theme::find_theme(crate::theme::DEFAULT_THEME_ID)
            } else {
                None
            }
        });
        if let Some(info) = info
            && let Some(path) = &info.hud_lib
        {
            match Self::load_from_path(path) {
                Ok(hud) => return hud,
                Err(err) => {
                    eprintln!("babry: 加载 HUD 插件 {} 失败 ({err})，回退内置默认 HUD", path.display());
                }
            }
        }
        Self::default_builtin()
    }

    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        // SAFETY: 仅加载显式位于主题包目录或测试指定路径的 `.so` 并校验协议版本。
        let lib = unsafe { libloading::Library::new(path) }
            .map_err(|e| format!("dlopen 失败: {e}"))?;
        let entry: libloading::Symbol<'_, BabryHudEntryFn> =
            unsafe { lib.get(BABRY_HUD_SYMBOL) }
                .map_err(|e| format!("缺少入口符号 babry_hud_v1: {e}"))?;
        let ptr = unsafe { entry() };
        if ptr.is_null() {
            return Err("babry_hud_v1 返回空指针".into());
        }
        let table = unsafe { &*ptr };
        if table.abi_version != BABRY_HUD_ABI_VERSION {
            return Err(format!(
                "ABI 版本不匹配: 插件 v{}, 宿主要求 v{BABRY_HUD_ABI_VERSION}",
                table.abi_version
            ));
        }
        let id = unsafe { table.id.as_str() }.to_string();
        let name = unsafe { table.name.as_str() }.to_string();
        // 同名旧插件可能仍使用旧色板。这里只探测兼容标记，绝不调用或解引用。
        let graphite = id == crate::theme::DEFAULT_THEME_ID
            // SAFETY: 仅检查静态标记是否存在，不读取指针指向的内容。
            && unsafe { lib.get::<*const u8>(b"babry_default_graphite_v1\0") }.is_ok();
        Ok(Self(Arc::new(HudInner {
            _lib: Some(lib),
            graphite,
            vtable: ptr,
            id,
            name,
        })))
    }

    #[inline]
    fn vtable(&self) -> &BabryHudV1 {
        // SAFETY: 若 `_lib` 为 `Some`，动态库持续存活；否则指向 `'static` 虚表。
        unsafe { &*self.0.vtable }
    }

    pub fn id(&self) -> &str {
        &self.0.id
    }

    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub fn shadow_margin(&self) -> f32 {
        (self.vtable().shadow_margin)()
    }

    pub fn needs_backdrop(&self) -> bool {
        (self.vtable().needs_backdrop)()
    }

    /// 供宿主绘制的二级卡片（OCR 结果框、长截图裁剪框）判断当前主题是否使用 0px 直角控件。
    pub fn is_sharp(&self) -> bool {
        !self.needs_backdrop()
    }

    pub(crate) fn uses_graphite(&self, dark: bool) -> bool {
        dark && self.0.graphite
    }

    pub fn selection_border(&self, dark: bool) -> [u8; 4] {
        (self.vtable().selection_border)(dark).to_array()
    }

    pub fn handle_boxes(&self, s: BoxF) -> [BoxF; 4] {
        let mut out = [HudRectF::default(); 4];
        (self.vtable().handle_boxes)(box_to_c(s), out.as_mut_ptr());
        out.map(box_from_c)
    }

    pub fn toolbar_bounds(&self, ui: &EditorUi, screen: (u32, u32), selection: BoxF) -> BoxF {
        with_state_c(ui, |state| {
            box_from_c((self.vtable().toolbar_bounds)(
                state,
                size_u(screen),
                box_to_c(selection),
            ))
        })
    }

    pub fn menu_bounds(
        &self,
        ui: &EditorUi,
        screen: (u32, u32),
        selection: BoxF,
        menu: Menu,
    ) -> BoxF {
        with_state_c(ui, |state| {
            box_from_c((self.vtable().menu_bounds)(
                state,
                size_u(screen),
                box_to_c(selection),
                menu_to_c(Some(menu)),
            ))
        })
    }

    pub fn hit_test(
        &self,
        ui: &EditorUi,
        screen: (u32, u32),
        selection: BoxF,
        point: (f64, f64),
    ) -> Option<Action> {
        with_state_c(ui, |state| {
            let mut action = HudActionC::default();
            let hit = (self.vtable().hit_test)(
                state,
                size_u(screen),
                box_to_c(selection),
                HudPointD {
                    x: point.0,
                    y: point.1,
                },
                &mut action,
            );
            if hit { action_from_c(action) } else { None }
        })
    }

    pub fn slider_value(
        &self,
        ui: &EditorUi,
        screen: (u32, u32),
        selection: BoxF,
        point: (f64, f64),
        strength: bool,
    ) -> u32 {
        with_state_c(ui, |state| {
            (self.vtable().slider_value)(
                state,
                size_u(screen),
                box_to_c(selection),
                HudPointD {
                    x: point.0,
                    y: point.1,
                },
                strength,
            )
        })
    }

    pub fn adjust_color(
        &self,
        ui: &EditorUi,
        menu_bounds: BoxF,
        track: Track,
        point: (f64, f64),
    ) -> ([f32; 3], [u8; 4]) {
        with_state_c(ui, |state| {
            let mut out_hsv = HudHsv::from_array(ui.picker.hsv());
            let mut out_color = HudRgba::from_array(ui.color);
            (self.vtable().adjust_color)(
                state,
                box_to_c(menu_bounds),
                track_to_c(track),
                HudPointD {
                    x: point.0,
                    y: point.1,
                },
                &mut out_hsv,
                &mut out_color,
            );
            (out_hsv.to_array(), out_color.to_array())
        })
    }

    pub fn tooltip_query(
        &self,
        ui: &EditorUi,
        screen: (u32, u32),
        selection: BoxF,
        fonts: &mut Fonts,
    ) -> Option<(BoxF, String)> {
        with_state_c(ui, |state| {
            with_font_api(fonts, |font_api| {
                let mut bounds = HudRectF::default();
                let mut buf = [0u8; 512];
                let mut len = 0usize;
                let ok = (self.vtable().tooltip_query)(
                    state,
                    size_u(screen),
                    box_to_c(selection),
                    font_api,
                    &mut bounds,
                    buf.as_mut_ptr(),
                    buf.len(),
                    &mut len,
                );
                if !ok {
                    return None;
                }
                let text = String::from_utf8_lossy(&buf[..len.min(buf.len())]).into_owned();
                Some((box_from_c(bounds), text))
            })
        })
    }

    pub fn label_box(&self, s: BoxF, text: &str, fonts: &mut Fonts, grid: f32) -> BoxF {
        with_font_api(fonts, |font_api| {
            box_from_c((self.vtable().label_box)(
                box_to_c(s),
                HudStrC::from_str(text),
                font_api,
                grid,
            ))
        })
    }

    pub fn selection_label_box(
        &self,
        ui: &EditorUi,
        s: BoxF,
        text: &str,
        fonts: &mut Fonts,
        screen: (u32, u32),
    ) -> BoxF {
        with_state_c(ui, |state| {
            with_font_api(fonts, |font_api| {
                box_from_c((self.vtable().selection_label_box)(
                    state,
                    box_to_c(s),
                    HudStrC::from_str(text),
                    font_api,
                    size_u(screen),
                ))
            })
        })
    }

    pub fn banner_box(
        &self,
        screen: (u32, u32),
        text: &str,
        fonts: &mut Fonts,
        grid: f32,
    ) -> BoxF {
        with_font_api(fonts, |font_api| {
            box_from_c((self.vtable().banner_box)(
                size_u(screen),
                HudStrC::from_str(text),
                font_api,
                grid,
            ))
        })
    }

    pub fn error_box(&self, screen: (u32, u32), grid: f32) -> BoxF {
        box_from_c((self.vtable().error_box)(size_u(screen), grid))
    }

    pub fn context_menu_size(&self, items: usize) -> (f32, f32) {
        let s: HudSizeF = (self.vtable().context_menu_size)(items);
        (s.width, s.height)
    }

    pub fn context_item_box(&self, index: usize) -> BoxF {
        box_from_c((self.vtable().context_item_box)(index))
    }

    pub fn context_hit(&self, items: usize, p: (f64, f64)) -> Option<usize> {
        let idx = (self.vtable().context_hit)(
            items,
            HudPointD {
                x: p.0,
                y: p.1,
            },
        );
        (idx < items).then_some(idx)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_panel(
        &self,
        bytes: &mut [u8],
        size: (u32, u32),
        transform: Transform,
        bounds: BoxF,
        radius: f32,
        dark: bool,
        backdrop: Option<Backdrop<'_>>,
    ) -> Result<(), String> {
        let ok = with_canvas_c(bytes, size, transform, |canvas| {
            with_backdrop_c(backdrop, |bg| {
                (self.vtable().draw_panel)(canvas, box_to_c(bounds), radius, dark, bg)
            })
        })?;
        ok.then_some(()).ok_or_else(|| "HUD 绘制面板失败".into())
    }

    pub fn draw_handle(
        &self,
        bytes: &mut [u8],
        size: (u32, u32),
        transform: Transform,
        bounds: BoxF,
        dark: bool,
    ) -> Result<(), String> {
        let ok = with_canvas_c(bytes, size, transform, |canvas| {
            (self.vtable().draw_handle)(canvas, box_to_c(bounds), dark)
        })?;
        ok.then_some(()).ok_or_else(|| "HUD 绘制手柄失败".into())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_label(
        &self,
        bytes: &mut [u8],
        size: (u32, u32),
        transform: Transform,
        bounds: BoxF,
        text: &str,
        fonts: &mut Fonts,
        backdrop: Option<Backdrop<'_>>,
        dark: bool,
        snapped: bool,
    ) -> Result<(), String> {
        let ok = with_canvas_c(bytes, size, transform, |canvas| {
            with_font_api(fonts, |font_api| {
                with_backdrop_c(backdrop, |bg| {
                    (self.vtable().draw_label)(
                        canvas,
                        box_to_c(bounds),
                        HudStrC::from_str(text),
                        font_api,
                        bg,
                        dark,
                        snapped,
                    )
                })
            })
        })?;
        ok.then_some(()).ok_or_else(|| "HUD 绘制尺寸标签失败".into())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_notice(
        &self,
        bytes: &mut [u8],
        size: (u32, u32),
        transform: Transform,
        bounds: BoxF,
        message: &str,
        kind: NoticeKind,
        fonts: &mut Fonts,
        backdrop: Option<Backdrop<'_>>,
        dark: bool,
    ) -> Result<(), String> {
        let kind_c = match kind {
            NoticeKind::Info => HUD_NOTICE_INFO,
            NoticeKind::Success => HUD_NOTICE_SUCCESS,
            NoticeKind::Error => HUD_NOTICE_ERROR,
        };
        let ok = with_canvas_c(bytes, size, transform, |canvas| {
            with_font_api(fonts, |font_api| {
                with_backdrop_c(backdrop, |bg| {
                    (self.vtable().draw_notice)(
                        canvas,
                        box_to_c(bounds),
                        HudStrC::from_str(message),
                        kind_c,
                        font_api,
                        bg,
                        dark,
                    )
                })
            })
        })?;
        ok.then_some(()).ok_or_else(|| "HUD 绘制通知横幅失败".into())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_tooltip(
        &self,
        bytes: &mut [u8],
        size: (u32, u32),
        transform: Transform,
        bounds: BoxF,
        label: &str,
        fonts: &mut Fonts,
        backdrop: Option<Backdrop<'_>>,
        dark: bool,
    ) -> Result<(), String> {
        let ok = with_canvas_c(bytes, size, transform, |canvas| {
            with_font_api(fonts, |font_api| {
                with_backdrop_c(backdrop, |bg| {
                    (self.vtable().draw_tooltip)(
                        canvas,
                        box_to_c(bounds),
                        HudStrC::from_str(label),
                        font_api,
                        bg,
                        dark,
                    )
                })
            })
        })?;
        ok.then_some(()).ok_or_else(|| "HUD 绘制提示失败".into())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_context_menu(
        &self,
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
        let items_c: Vec<HudStrC> = items.iter().map(|s| HudStrC::from_str(s)).collect();
        let ok = with_canvas_c(bytes, size, transform, |canvas| {
            with_font_api(fonts, |font_api| {
                (self.vtable().draw_context_menu)(
                    canvas,
                    HudPointF {
                        x: origin.0,
                        y: origin.1,
                    },
                    items_c.as_ptr(),
                    items_c.len(),
                    hover.unwrap_or(usize::MAX),
                    danger.unwrap_or(usize::MAX),
                    font_api,
                    dark,
                )
            })
        })?;
        ok.then_some(())
            .ok_or_else(|| "HUD 绘制右键菜单失败".into())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_toolbar(
        &self,
        bytes: &mut [u8],
        size: (u32, u32),
        transform: Transform,
        logical: (u32, u32),
        selection: BoxF,
        ui: &EditorUi,
        fonts: &mut Fonts,
        backdrop: Option<Backdrop<'_>>,
    ) -> Result<(), String> {
        let ok = with_canvas_c(bytes, size, transform, |canvas| {
            with_state_c(ui, |state| {
                with_font_api(fonts, |font_api| {
                    with_backdrop_c(backdrop, |bg| {
                        (self.vtable().draw_toolbar)(
                            canvas,
                            size_u(logical),
                            box_to_c(selection),
                            state,
                            font_api,
                            bg,
                        )
                    })
                })
            })
        })?;
        ok.then_some(()).ok_or_else(|| "HUD 绘制工具栏失败".into())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_menu(
        &self,
        bytes: &mut [u8],
        size: (u32, u32),
        transform: Transform,
        logical: (u32, u32),
        selection: BoxF,
        ui: &EditorUi,
        fonts: &mut Fonts,
        backdrop: Option<Backdrop<'_>>,
    ) -> Result<(), String> {
        let ok = with_canvas_c(bytes, size, transform, |canvas| {
            with_state_c(ui, |state| {
                with_font_api(fonts, |font_api| {
                    with_backdrop_c(backdrop, |bg| {
                        (self.vtable().draw_menu)(
                            canvas,
                            size_u(logical),
                            box_to_c(selection),
                            state,
                            font_api,
                            bg,
                        )
                    })
                })
            })
        })?;
        ok.then_some(()).ok_or_else(|| "HUD 绘制菜单失败".into())
    }
}

// ---------------------------------------------------------------------------
// 内部 C-ABI 类型转换与回调适配
// ---------------------------------------------------------------------------

#[inline]
fn box_to_c(b: BoxF) -> HudRectF {
    HudRectF {
        x: b.x,
        y: b.y,
        width: b.width,
        height: b.height,
    }
}

#[inline]
fn box_from_c(b: HudRectF) -> BoxF {
    BoxF {
        x: b.x,
        y: b.y,
        width: b.width,
        height: b.height,
    }
}

#[inline]
fn size_u(s: (u32, u32)) -> HudSizeU {
    HudSizeU {
        width: s.0,
        height: s.1,
    }
}

fn menu_to_c(menu: Option<Menu>) -> u8 {
    match menu {
        None => HUD_MENU_NONE,
        Some(Menu::Shapes) => HUD_MENU_SHAPES,
        Some(Menu::Effects) => HUD_MENU_EFFECTS,
        Some(Menu::Colors) => HUD_MENU_COLORS,
    }
}

fn track_to_c(t: Track) -> u8 {
    match t {
        Track::SaturationValue => HUD_TRACK_SV,
        Track::Hue => HUD_TRACK_HUE,
        Track::Alpha => HUD_TRACK_ALPHA,
    }
}

fn action_to_c(action: Option<Action>) -> HudActionC {
    let Some(action) = action else {
        return HudActionC::default();
    };
    let mut c = HudActionC::default();
    match action {
        Action::Tool(t) => {
            c.kind = HUD_ACTION_TOOL;
            c.u32_arg = u32::from(t);
        }
        Action::Open(m) => {
            c.kind = HUD_ACTION_OPEN;
            c.subkind = menu_to_c(Some(m));
        }
        Action::Shape(s) => {
            c.kind = HUD_ACTION_SHAPE;
            c.u32_arg = u32::from(s);
        }
        Action::Effect(e) => {
            c.kind = HUD_ACTION_EFFECT;
            c.u32_arg = u32::from(e);
        }
        Action::Color(rgba) => {
            c.kind = HUD_ACTION_COLOR;
            c.color_arg = HudRgba::from_array(rgba);
        }
        Action::Picker(pick) => {
            c.kind = HUD_ACTION_PICKER;
            match pick {
                Pick::Tab(custom) => {
                    c.subkind = HUD_PICK_TAB;
                    c.u32_arg = u32::from(custom);
                }
                Pick::Sample => c.subkind = HUD_PICK_SAMPLE,
                Pick::Swatch(i) => {
                    c.subkind = HUD_PICK_SWATCH;
                    c.u32_arg = i as u32;
                }
                Pick::Recent(i) => {
                    c.subkind = HUD_PICK_RECENT;
                    c.u32_arg = i as u32;
                }
                Pick::Adjust(t) => {
                    c.subkind = HUD_PICK_ADJUST;
                    c.u32_arg = u32::from(track_to_c(t));
                }
                Pick::Input(crate::native_ui::picker::Field::Hex) => {
                    c.subkind = HUD_PICK_INPUT;
                    c.u32_arg = u32::from(HUD_FIELD_HEX);
                }
                Pick::Input(crate::native_ui::picker::Field::Opacity) => {
                    c.subkind = HUD_PICK_INPUT;
                    c.u32_arg = u32::from(HUD_FIELD_OPACITY);
                }
                Pick::Copy => c.subkind = HUD_PICK_COPY,
                Pick::Background => c.subkind = HUD_PICK_BACKGROUND,
            }
        }
        Action::Preset(v) => {
            c.kind = HUD_ACTION_PRESET;
            c.u32_arg = v;
        }
        Action::Undo => c.kind = HUD_ACTION_UNDO,
        Action::Redo => c.kind = HUD_ACTION_REDO,
        Action::Ocr => c.kind = HUD_ACTION_OCR,
        Action::Pin => c.kind = HUD_ACTION_PIN,
        Action::Save => c.kind = HUD_ACTION_SAVE,
        Action::Cancel => c.kind = HUD_ACTION_CANCEL,
        Action::Copy => c.kind = HUD_ACTION_COPY,
        Action::Longshot => c.kind = HUD_ACTION_LONGSHOT,
        Action::Grip => c.kind = HUD_ACTION_GRIP,
        Action::Width => c.kind = HUD_ACTION_WIDTH,
        Action::Number => c.kind = HUD_ACTION_NUMBER,
        Action::Strength => c.kind = HUD_ACTION_STRENGTH,
        Action::StrengthNumber => c.kind = HUD_ACTION_STRENGTH_NUMBER,
        Action::Blank => c.kind = HUD_ACTION_BLANK,
        Action::Dismiss => c.kind = HUD_ACTION_DISMISS,
    }
    c
}

fn action_from_c(c: HudActionC) -> Option<Action> {
    match c.kind {
        HUD_ACTION_NONE => None,
        HUD_ACTION_TOOL => Some(Action::Tool(c.u32_arg as u8)),
        HUD_ACTION_OPEN => match c.subkind {
            HUD_MENU_SHAPES => Some(Action::Open(Menu::Shapes)),
            HUD_MENU_EFFECTS => Some(Action::Open(Menu::Effects)),
            HUD_MENU_COLORS => Some(Action::Open(Menu::Colors)),
            _ => None,
        },
        HUD_ACTION_SHAPE => Some(Action::Shape(c.u32_arg as u8)),
        HUD_ACTION_EFFECT => Some(Action::Effect(c.u32_arg as u8)),
        HUD_ACTION_COLOR => Some(Action::Color(c.color_arg.to_array())),
        HUD_ACTION_PICKER => {
            let pick = match c.subkind {
                HUD_PICK_TAB => Pick::Tab(c.u32_arg != 0),
                HUD_PICK_SAMPLE => Pick::Sample,
                HUD_PICK_SWATCH => Pick::Swatch(c.u32_arg as usize),
                HUD_PICK_RECENT => Pick::Recent(c.u32_arg as usize),
                HUD_PICK_ADJUST => match c.u32_arg as u8 {
                    HUD_TRACK_SV => Pick::Adjust(Track::SaturationValue),
                    HUD_TRACK_HUE => Pick::Adjust(Track::Hue),
                    _ => Pick::Adjust(Track::Alpha),
                },
                HUD_PICK_INPUT => match c.u32_arg as u8 {
                    HUD_FIELD_HEX => Pick::Input(crate::native_ui::picker::Field::Hex),
                    _ => Pick::Input(crate::native_ui::picker::Field::Opacity),
                },
                HUD_PICK_COPY => Pick::Copy,
                _ => Pick::Background,
            };
            Some(Action::Picker(pick))
        }
        HUD_ACTION_PRESET => Some(Action::Preset(c.u32_arg)),
        HUD_ACTION_UNDO => Some(Action::Undo),
        HUD_ACTION_REDO => Some(Action::Redo),
        HUD_ACTION_OCR => Some(Action::Ocr),
        HUD_ACTION_PIN => Some(Action::Pin),
        HUD_ACTION_SAVE => Some(Action::Save),
        HUD_ACTION_CANCEL => Some(Action::Cancel),
        HUD_ACTION_COPY => Some(Action::Copy),
        HUD_ACTION_LONGSHOT => Some(Action::Longshot),
        HUD_ACTION_GRIP => Some(Action::Grip),
        HUD_ACTION_WIDTH => Some(Action::Width),
        HUD_ACTION_NUMBER => Some(Action::Number),
        HUD_ACTION_STRENGTH => Some(Action::Strength),
        HUD_ACTION_STRENGTH_NUMBER => Some(Action::StrengthNumber),
        HUD_ACTION_BLANK => Some(Action::Blank),
        HUD_ACTION_DISMISS => Some(Action::Dismiss),
        _ => None,
    }
}

fn with_state_c<R>(ui: &EditorUi, f: impl FnOnce(*const HudStateC) -> R) -> R {
    let tool_ranges = [
        ui.tools.rectangle,
        ui.tools.square,
        ui.tools.circle,
        ui.tools.line,
        ui.tools.arrow,
        ui.tools.pen,
        ui.tools.text,
        ui.tools.number,
        ui.tools.mosaic,
        ui.tools.blur,
        ui.tools.eraser,
        ui.tools.highlighter,
    ]
    .map(|r| HudToolRangeC {
        min: r.min,
        max: r.max,
        default_val: r.default,
    });
    let recent: Vec<HudRgba> = ui
        .picker
        .recent
        .iter()
        .copied()
        .map(HudRgba::from_array)
        .collect();
    let (number_input_active, number_input_text) = match &ui.number_input {
        None => (0u8, HudStrC::default()),
        Some((strength, s)) => (if *strength { 2 } else { 1 }, HudStrC::from_str(s)),
    };
    let (picker_input_field, picker_input_text) = match &ui.picker.input {
        None => (HUD_FIELD_NONE, HudStrC::default()),
        Some((crate::native_ui::picker::Field::Hex, s)) => (HUD_FIELD_HEX, HudStrC::from_str(s)),
        Some((crate::native_ui::picker::Field::Opacity, s)) => {
            (HUD_FIELD_OPACITY, HudStrC::from_str(s))
        }
    };
    let state = HudStateC {
        editing: ui.editing,
        dark: ui.dark,
        tool: ui.tool,
        shape: ui.shape,
        effect: ui.effect,
        menu: menu_to_c(ui.menu),
        ocr_enabled: ui.ocr_enabled,
        ocr_busy: ui.ocr_busy,
        longshot: ui.longshot,
        trim_state: match ui.trim {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        },
        has_toolbar_position: ui.toolbar_position.is_some(),
        number_input_active,
        toolbar_position: ui
            .toolbar_position
            .map_or(HudPointF::default(), |(x, y)| HudPointF { x, y }),
        grid: ui.grid,
        color: HudRgba::from_array(ui.color),
        tool_ranges,
        tool_values: ui.tool_values,
        blur_strength_range: {
            let r = ui.strength_range();
            HudToolRangeC {
                min: r.min,
                max: r.max,
                default_val: r.default,
            }
        },
        strength: ui.active_strength(),
        next_number: ui.next_number,
        pointer: HudPointD {
            x: ui.pointer.0,
            y: ui.pointer.1,
        },
        pressed: action_to_c(ui.pressed),
        number_input_text,
        picker_custom: ui.picker.custom,
        picker_sampling: ui.picker.sampling,
        picker_input_field,
        _pad: 0,
        picker_input_text,
        picker_recent_ptr: recent.as_ptr(),
        picker_recent_len: recent.len(),
        picker_hsv: HudHsv::from_array(ui.picker.hsv()),
    };
    f(&state)
}

extern "C" fn font_measure_trampoline(
    ctx: *mut c_void,
    text: HudStrC,
    size: f32,
    wrap: f32,
) -> HudTextMetricsC {
    if ctx.is_null() {
        return HudTextMetricsC::default();
    }
    let fonts = unsafe { &mut *(ctx as *mut Fonts) };
    let s = unsafe { text.as_str() };
    let (w, h, cx, cy) = fonts.measure(s, size, wrap);
    HudTextMetricsC {
        width: w,
        height: h,
        caret_x: cx,
        caret_y: cy,
    }
}

extern "C" fn font_outline_trampoline(
    ctx: *mut c_void,
    text: HudStrC,
    x: f32,
    y: f32,
    size: f32,
    wrap: f32,
    sink: HudGlyphSinkFn,
    sink_user_data: *mut c_void,
) -> HudSizeF {
    if ctx.is_null() {
        return HudSizeF::default();
    }
    let fonts = unsafe { &mut *(ctx as *mut Fonts) };
    let s = unsafe { text.as_str() };
    let mut verbs: Vec<HudPathVerbC> = Vec::with_capacity(32);
    let (w, h) = fonts.text(s, x, y, size, wrap, |path| {
        verbs.clear();
        for seg in path.segments() {
            let v = match seg {
                PathSegment::MoveTo(p) => HudPathVerbC {
                    verb: HUD_VERB_MOVE_TO,
                    _pad: [0; 3],
                    points: [p.x, p.y, 0.0, 0.0, 0.0, 0.0],
                },
                PathSegment::LineTo(p) => HudPathVerbC {
                    verb: HUD_VERB_LINE_TO,
                    _pad: [0; 3],
                    points: [p.x, p.y, 0.0, 0.0, 0.0, 0.0],
                },
                PathSegment::QuadTo(p1, p) => HudPathVerbC {
                    verb: HUD_VERB_QUAD_TO,
                    _pad: [0; 3],
                    points: [p1.x, p1.y, p.x, p.y, 0.0, 0.0],
                },
                PathSegment::CubicTo(p1, p2, p) => HudPathVerbC {
                    verb: HUD_VERB_CUBIC_TO,
                    _pad: [0; 3],
                    points: [p1.x, p1.y, p2.x, p2.y, p.x, p.y],
                },
                PathSegment::Close => HudPathVerbC {
                    verb: HUD_VERB_CLOSE,
                    _pad: [0; 3],
                    points: [0.0; 6],
                },
            };
            verbs.push(v);
        }
        if !verbs.is_empty() {
            sink(sink_user_data, verbs.as_ptr(), verbs.len());
        }
    });
    HudSizeF {
        width: w,
        height: h,
    }
}

fn with_font_api<R>(fonts: &mut Fonts, f: impl FnOnce(*const HudFontApiC) -> R) -> R {
    let api = HudFontApiC {
        ctx: fonts as *mut Fonts as *mut c_void,
        measure: font_measure_trampoline,
        outline: font_outline_trampoline,
    };
    f(&api)
}

fn with_canvas_c<R>(
    bytes: &mut [u8],
    size: (u32, u32),
    transform: Transform,
    f: impl FnOnce(*mut HudCanvasC) -> R,
) -> Result<R, String> {
    let required = size
        .0
        .checked_mul(size.1)
        .and_then(|px| px.checked_mul(4))
        .ok_or("绘制平面尺寸溢出")? as usize;
    if size.0 == 0 || size.1 == 0 || bytes.len() < required {
        return Err("绘制平面尺寸无效".into());
    }
    let mut canvas = HudCanvasC {
        data: bytes.as_mut_ptr(),
        len: bytes.len(),
        width: size.0,
        height: size.1,
        sx: transform.sx,
        kx: transform.kx,
        ky: transform.ky,
        sy: transform.sy,
        tx: transform.tx,
        ty: transform.ty,
    };
    Ok(f(&mut canvas))
}

fn with_backdrop_c<R>(
    backdrop: Option<Backdrop<'_>>,
    f: impl FnOnce(*const HudBackdropC) -> R,
) -> R {
    let bg = match backdrop {
        None => HudBackdropC::none(),
        Some(Backdrop::LiveFrame) => HudBackdropC {
            kind: HUD_BACKDROP_LIVE_FRAME,
            ..HudBackdropC::none()
        },
        Some(Backdrop::Shm {
            source,
            selection,
            physical,
            logical,
        }) => {
            let slice = source.bytes();
            HudBackdropC {
                kind: HUD_BACKDROP_SHM_BGRA,
                _pad: [0; 3],
                data: slice.as_ptr(),
                len: slice.len(),
                width: source.width(),
                height: source.height(),
                stride: source.stride(),
                sel_x: selection.x,
                sel_y: selection.y,
                sel_w: selection.width,
                sel_h: selection.height,
                physical_w: physical.0,
                physical_h: physical.1,
                logical_w: logical.0,
                logical_h: logical.1,
            }
        }
    };
    f(&bg)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn rejects_invalid_plugin_and_falls_back_to_default() {
        let missing = PathBuf::from("/tmp/babry-nonexistent-plugin-12345.so");
        assert!(LoadedHud::load_from_path(&missing).is_err());

        let fallback = LoadedHud::load("theme-that-does-not-exist");
        assert_eq!(fallback.id(), "default");
        assert_eq!(fallback.shadow_margin(), 12.0);
        assert!(fallback.needs_backdrop());
    }

    #[test]
    fn loads_compiled_default_cdylib_over_c_abi() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let target_dir = std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| manifest_dir.join("target"));
        let candidates = [
            target_dir.join("debug/libbabry_hud.so"),
            target_dir.join("release/libbabry_hud.so"),
            target_dir.join("release/themes/default/libbabry_hud.so"),
        ];
        let Some(so_path) = candidates.into_iter().find(|p| p.is_file()) else {
            return;
        };
        let hud = LoadedHud::load_from_path(&so_path).expect("load compiled libbabry_hud.so");
        assert_eq!(hud.id(), "default");
        assert_eq!(hud.shadow_margin(), 12.0);
        assert!(hud.needs_backdrop());

        let ui = EditorUi {
            editing: true,
            ..Default::default()
        };
        let screen = (1280, 800);
        let sel = BoxF {
            x: 100.0,
            y: 100.0,
            width: 500.0,
            height: 300.0,
        };
        let bar = hud.toolbar_bounds(&ui, screen, sel);
        assert!(bar.width >= 520.0 && bar.height > 40.0);

        let mut frame = vec![0u8; 1280 * 240 * 4];
        let mut fonts = Fonts::new();
        hud.draw_toolbar(
            &mut frame,
            (1280, 240),
            Transform::identity(),
            screen,
            BoxF {
                x: 40.0,
                y: 20.0,
                width: 400.0,
                height: 80.0,
            },
            &ui,
            &mut fonts,
            None,
        )
        .unwrap();
        assert!(frame.iter().any(|&b| b != 0));
    }
}

