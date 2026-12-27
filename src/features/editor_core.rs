//! 编辑器核心：选区、标注、撤销栈、工具栏状态与输入处理，与显示后端无关。
//!
//! Wayland（SCTK 子表面场景）、长图画布和 X11 前端都只负责把窗口事件翻译成这里
//! 的调用，并按 `damaged`/`dirty` 重绘。所有坐标：标注与选区使用图像物理像素，
//! 指针使用输出逻辑坐标；`view` 是屏幕物理原点对应的图像坐标（长图滚动时变化）。
use crate::{
    clipboard,
    config::{self, OcrAfterCopy, OcrConfig, TranslateConfig},
    core::RectPx,
    export,
    font::Fonts,
    marks::{self, Mark},
    native_ui::reading::{Hit as ReadingHit, LangMenuKind, Panel as ReadingPanel},
    native_ui::{self, Action, BoxF, Menu, NoticeKind, Pick, ToolSlot, Track, picker},
    nudge::{Direction, Nudge, Operation},
    ocr,
    shm_image::ShmImage,
    smart_select,
    translate::{self, TranslateRequest, TranslateResult},
};
use smithay_client_toolkit::seat::keyboard::Keysym;
use std::{
    borrow::Cow,
    os::{
        fd::{AsRawFd, RawFd},
        unix::net::UnixStream,
    },
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};

/// 先发布结果再关闭通知端。即使任务完成早于 poll，文件描述符也保持就绪。
struct Job<T> {
    ready: UnixStream,
    result: Receiver<Result<T, String>>,
}

impl<T: Send + 'static> Job<T> {
    fn spawn(
        name: &str,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> Result<Self, String> {
        let (ready, signal) = UnixStream::pair().map_err(|e| e.to_string())?;
        let (sender, result) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let _ = sender.send(work());
                drop(signal);
            })
            .map_err(|e| format!("启动后台任务失败: {e}"))?;
        Ok(Self { ready, result })
    }

    fn poll(slot: &mut Option<Self>) -> Option<Result<T, String>> {
        let result = match slot.as_ref()?.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => Err("后台任务意外退出".into()),
            Err(TryRecvError::Empty) => return None,
        };
        *slot = None;
        Some(result)
    }
}

#[derive(Clone, Copy)]
enum Destination {
    Save,
    Copy,
    Pin,
}

/// 共享只读截图和字体映射，仅复制用户的标注，排除悬停框和 OCR 提示。
struct Snapshot {
    source: Arc<ShmImage>,
    selection: RectPx,
    marks: Vec<Mark>,
    fonts: Fonts,
}

impl Snapshot {
    fn export(
        mut self,
        directory: PathBuf,
        output: Option<String>,
        dest: Destination,
        format: config::ImageFormat,
        compression: png::Compression,
    ) -> Result<(), String> {
        let path = export::save_new_format(
            &config::output_path_for(&directory, format)?,
            &self.source,
            self.selection,
            &self.marks,
            &mut self.fonts,
            compression,
            format,
        )?;
        match dest {
            Destination::Save => eprintln!("已保存: {}", path.display()),
            Destination::Copy => clipboard::copy_png(&path)?,
            Destination::Pin => {
                let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
                if let Some(output) = output {
                    command.args(["--output", &output]);
                }
                command
                    .arg("--pin")
                    .arg(&path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::inherit())
                    .spawn()
                    .map_err(|e| format!("无法启动贴图: {e}"))?;
            }
        }
        Ok(())
    }

    fn recognize(
        mut self,
        config: OcrConfig,
        translate_config: TranslateConfig,
        screen: (u32, u32),
        selection: BoxF,
        toolbar: BoxF,
    ) -> Result<Option<Box<ReadingPanel>>, String> {
        let sel = self.selection;
        let result = ocr::run_encoded(sel.width, sel.height, &config, |out| {
            export::encode_png(out, &self.source, sel, &self.marks, &mut self.fonts)
        })?;
        let reading = crate::ocr_text::Reading::from(result);
        Ok((!reading.text.trim().is_empty()).then(|| {
            let translate_opt =
                (config.is_available() && translate_config.is_available()).then_some(&translate_config);
            Box::new(ReadingPanel::new_with_translate(
                reading,
                translate_opt,
                &mut self.fonts,
                screen,
                selection,
                toolbar,
            ))
        }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LongshotRequest {
    /// 以该选区（图像物理像素）开始。
    Start(RectPx),
    Stop,
}

pub struct OverlayGuard {
    pub committed: usize,
    pub pending: bool,
    frame: bool,
}

/// 前端无关的指针形状。`Resize` 的参数与 `selection_edge` 的边号一致。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    Default,
    Crosshair,
    Move,
    Grab,
    Grabbing,
    Text,
    Resize(u8),
    /// 画笔类工具的作用范围：直径（屏幕物理像素），前端画成双色圆环。
    Brush(u32),
}

/// 撤销栈中的一步编辑；标注本身保存在 `marks` 中，移动只记录位移，
/// 缩放和旋转记录变换前的标注。
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Add,
    Move { index: usize, dx: f32, dy: f32 },
    Transform { index: usize, before: Box<Mark> },
}

/// 重做栈：撤销“新增”时保留被移除的标注，撤销“移动”只需位移，
/// 撤销变换时保留变换后的标注。
#[derive(Clone, Debug)]
pub enum Redo {
    Add(Mark),
    Move { index: usize, dx: f32, dy: f32 },
    Transform { index: usize, after: Box<Mark> },
}

/// 选中框上的控制点。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// 四角等比缩放；参数为角号：0 左上、1 右上、2 左下、3 右下。
    Scale(u8),
    Rotate,
}

#[derive(Clone, Copy, Debug)]
pub enum PointerDrag {
    Trim {
        top: bool,
        start: f64,
        origin: i32,
        ratio: f64,
    },
    Select {
        start: (f64, f64),
    },
    Move {
        start: (f64, f64),
        origin: RectPx,
    },
    Resize {
        start: (f64, f64),
        origin: RectPx,
        edge: u8,
    },
    Mark,
    /// 无工具或绘图工具下拖动已有标注；`moved` 为累计位移（物理像素）。
    MoveMark {
        index: usize,
        last: (f32, f32),
        moved: (f32, f32),
        edit_on_click: bool,
    },
    /// 正在编辑文字时按下文字区域：拖动平移，单击移动光标。
    MoveEditingText {
        start: (f64, f64),
        last: (f32, f32),
        moved: (f32, f32),
    },
    /// 拖动选中框的控制点；`start` 为按下时到中心的距离（缩放）或角度（旋转）。
    /// 变换前的标注保存在 `Core::transform_origin`。
    TransformMark {
        index: usize,
        handle: Handle,
        center: (f32, f32),
        start: f32,
    },
    Toolbar {
        offset: (f64, f64),
    },
    // 在调色板外单击只收起面板，拖动则从按下点直接开始画。
    AfterPicker((f64, f64)),
    Color(Track),
    Slider {
        strength: bool,
    },
}

/// 滚动时 selection 仍是屏幕上的取帧区域。这里的行号相对于完整长图，
/// 下边界为 None 时随新内容增长，手动向上拖动后固定在指定行。
#[derive(Default)]
struct LiveTrim {
    top: i32,
    bottom: Option<i32>,
}

impl LiveTrim {
    fn rect(&self, width: u32, height: u32) -> RectPx {
        let end = height as i32;
        let top = self.top.clamp(0, end - 1);
        let bottom = self.bottom.unwrap_or(end).clamp(top + 1, end);
        RectPx::new(0, top, width, (bottom - top) as u32)
    }
}

pub struct Core {
    pub source: Arc<ShmImage>,
    /// 屏幕物理尺寸（截图模式下等于图像尺寸）。
    pub physical: (u32, u32),
    pub logical: (u32, u32),
    /// 屏幕物理 (0, 0) 对应的图像坐标；只有长图画布会滚动。
    pub view: (i32, i32),
    /// 长图画布：视窗位置固定，选区为实际导出范围。
    pub canvas: bool,
    /// 长图画布在屏幕上的窗口（屏幕物理像素），即开始长截图时的选区。
    pub window: RectPx,
    /// 长图画布窗口外显示的原截图。
    pub backdrop: Option<Arc<ShmImage>>,
    pub selection: RectPx,
    /// 当前选区是否处于智能吸附状态（由窗口种子或悬停/滚轮层级产生）。
    pub snapped: bool,
    pub candidates: Vec<smart_select::Candidate>,
    pub candidates_pending: Option<smart_select::Pending>,
    /// 用户尚未悬停或拖动时，候选到达后可用吸附后的窗口种子替换初始选区。
    pub hovered: bool,
    /// 仅记录分析未结束时的真实移动，首次 Enter 仍保留焦点窗口。
    pending_motion: Option<(f64, f64)>,
    pub hover: smart_select::Cursor,
    /// 键盘微调时的指针锚点，避免手抖马上触发重新吸附。
    nudge_anchor: Option<(f64, f64)>,
    pub ui: native_ui::EditorUi,
    pub fonts: Fonts,
    pub marks: Vec<Mark>,
    /// 仅在旧笔画或底图变化时递增；追加新笔画不需要作废历史前缀。
    pub history_epoch: u64,
    pub trace_strokes: bool,
    pub pending: Option<Mark>,
    /// 无工具时点中的标注，显示选中框和缩放/旋转控制点。
    pub picked: Option<usize>,
    pub transform_origin: Option<Mark>,
    pub edits: Vec<Edit>,
    pub redo: Vec<Redo>,
    pub text_editing: bool,
    /// 正在二次编辑的已提交文字索引与编辑前快照。
    pub editing_mark: Option<(usize, Box<Mark>)>,
    /// 文字编辑光标的 UTF-8 字节偏移。
    pub text_cursor: usize,
    last_click: Option<(Instant, usize, (f64, f64))>,
    pub preedit: String,
    pub pointer_drag: Option<PointerDrag>,
    pub ctrl: bool,
    pub shift: bool,
    pub save_dir: PathBuf,
    pub output_name: Option<String>,
    pub ocr_config: OcrConfig,
    pub translate_config: TranslateConfig,
    save_format: config::ImageFormat,
    compression: png::Compression,
    ocr_pending: Option<Job<Option<Box<ReadingPanel>>>>,
    translate_pending: Option<Job<(u64, Result<TranslateResult, String>)>>,
    translate_gen: u64,
    export_pending: Option<Job<()>>,
    pub exit: bool,
    /// 工具栏长截图按钮发出的请求，由前端处理。
    pub longshot: Option<LongshotRequest>,
    /// 滚动时只有预览框和工具栏接收输入，截图区域交给下方窗口。
    pub capturing: bool,
    /// 长截图期间显示在选区上方的进度文字。
    pub capture_status: String,
    pub preview: Option<crate::stitch::Preview>,
    live_trim: LiveTrim,
    pub dirty: bool,
    /// 需要重绘的图像区域（标注变化），由前端取走。
    pub damaged: Vec<RectPx>,
}

/// 构造核心状态所需的会话参数。
pub struct CoreInit {
    pub source: Arc<ShmImage>,
    pub physical: (u32, u32),
    pub logical: (u32, u32),
    pub selection: RectPx,
    pub direct_edit: bool,
    pub canvas: bool,
    pub save_dir: PathBuf,
    pub output: Option<String>,
    pub candidates: Option<smart_select::Pending>,
    pub settings: config::EditorSettings,
}

impl Drop for Core {
    fn drop(&mut self) {
        // 合成器若提前关闭窗口，也要写完已确认的导出，不能在写 PNG 时退出进程。
        if let Some(job) = self.export_pending.take() {
            let _ = job.result.recv();
        }
    }
}

impl Core {
    pub fn new(mut init: CoreInit) -> Self {
        let ocr_enabled = init.settings.ocr.is_available();
        let full = RectPx::new(0, 0, init.source.width(), init.source.height());
        let snapped = !init.direct_edit && !init.canvas && init.selection != full;
        let mut core = Self {
            physical: init.physical,
            logical: init.logical,
            view: (0, 0),
            canvas: init.canvas,
            window: RectPx::new(0, 0, init.physical.0, init.physical.1),
            backdrop: None,
            selection: init.selection,
            snapped,
            candidates: init
                .candidates
                .as_mut()
                .map(|p| std::mem::take(&mut p.windows))
                .unwrap_or_default(),
            candidates_pending: init.candidates,
            hovered: false,
            pending_motion: None,
            hover: smart_select::Cursor::default(),
            nudge_anchor: None,
            ui: {
                let mut ui = native_ui::EditorUi::with_tools(init.settings.tools);
                ui.editing = init.direct_edit || init.canvas;
                ui.ocr_enabled = ocr_enabled;
                ui.dark = init.settings.appearance.is_dark();
                ui.hud = crate::hud::LoadedHud::load(&init.settings.theme);
                ui
            },
            fonts: Fonts::from_config(init.settings.font.clone()),
            marks: Vec::new(),
            history_epoch: 0,
            trace_strokes: std::env::var_os("BABRY_TRACE_STROKES").is_some(),
            pending: None,
            picked: None,
            transform_origin: None,
            edits: Vec::new(),
            redo: Vec::new(),
            text_editing: false,
            editing_mark: None,
            text_cursor: 0,
            last_click: None,
            preedit: String::new(),
            pointer_drag: None,
            ctrl: false,
            shift: false,
            save_dir: init.save_dir,
            output_name: init.output,
            ocr_config: init.settings.ocr,
            translate_config: init.settings.translate,
            save_format: init.settings.save_format,
            compression: init.settings.compression,
            ocr_pending: None,
            translate_pending: None,
            translate_gen: 0,
            export_pending: None,
            exit: false,
            longshot: None,
            capturing: false,
            capture_status: String::new(),
            preview: None,
            live_trim: LiveTrim::default(),
            dirty: true,
            damaged: Vec::new(),
            source: init.source,
        };
        if core.canvas {
            // 窄图/矮图按原尺寸在屏幕中央展示，超大图像从顶部开始滚动。
            let (iw, ih) = (core.source.width() as i32, core.source.height() as i32);
            let (sw, sh) = (core.physical.0 as i32, core.physical.1 as i32);
            let (win_x, win_w) = if iw <= sw {
                ((sw - iw) / 2, iw as u32)
            } else {
                (0, sw as u32)
            };
            let (win_y, win_h) = if ih <= sh {
                ((sh - ih) / 2, ih as u32)
            } else {
                (0, sh as u32)
            };
            core.window = RectPx::new(win_x, win_y, win_w.max(1), win_h.max(1));
            core.view = (-win_x, -win_y);
        }
        core
    }

    pub fn begin_capture(&mut self, status: String) {
        self.live_trim = LiveTrim::default();
        self.capturing = true;
        self.ui.longshot = true;
        self.capture_status = status;
        self.dirty = true;
    }

    /// 达到拼接上限或取帧失败时，鼠标可能仍按在手柄上。
    pub fn end_capture(&mut self) {
        self.capturing = false;
        self.ui.longshot = false;
        self.capture_status.clear();
        self.preview = None;
        self.pointer_drag = None;
        self.ui.pressed = None;
        self.dirty = true;
    }

    pub fn preview_crop(&self, page: &crate::stitch::Preview) -> RectPx {
        if self.capturing {
            self.live_trim.rect(page.width, page.height)
        } else {
            self.selection
        }
    }

    /// 长截图结束：拼接结果放进原选区的位置和大小里，作为可滚动的页面继续编辑；
    /// 选区外仍显示原截图的遮罩，与普通截图编辑页一致。已有标注按选区原点平移。
    pub fn enter_canvas(&mut self, image: ShmImage) {
        self.nudge_anchor = None;
        self.preview = crate::stitch::Preview::from_image(&image);
        self.ui.trim = self.preview.as_ref().map(|_| true);
        self.commit_pending();
        self.clear_ocr();
        self.picked = None;
        let window = self.selection;
        let translate = |mark: &mut Mark| mark.translate(-window.x as f32, -window.y as f32);
        self.marks.iter_mut().for_each(translate);
        // 位移记录是相对量，只有撤销和重做中的绝对坐标快照需要一起平移。
        for edit in &mut self.edits {
            if let Edit::Transform { before, .. } = edit {
                translate(before);
            }
        }
        for redo in &mut self.redo {
            match redo {
                Redo::Add(mark) => translate(mark),
                Redo::Transform { after, .. } => translate(after),
                Redo::Move { .. } => {}
            }
        }
        self.backdrop = Some(std::mem::replace(&mut self.source, Arc::new(image)));
        self.history_epoch = self.history_epoch.wrapping_add(1);
        self.canvas = true;
        // 停止时可能又拼进最后一帧，以最终画布的尺寸解析跟随中的下边界。
        self.selection =
            std::mem::take(&mut self.live_trim).rect(self.source.width(), self.source.height());
        // 页面宽度可能因逻辑坐标取整比原选区少一两个像素，窗口取二者较小值。
        self.window = RectPx::new(
            window.x,
            window.y,
            window.width.min(self.source.width()),
            window.height.min(self.source.height()),
        );
        let start = self
            .selection
            .y
            .min((self.source.height() - self.window.height) as i32);
        self.view = (-self.window.x, start - self.window.y);
        self.ui.editing = true;
        self.damage(Some(self.selection));
    }

    pub fn overview(&self) -> Option<native_ui::overview::Layout> {
        if !self.capturing
            && (self.ui.trim != Some(true)
                || self.ui.ocr_result.is_some()
                || self.ui.picker.sampling)
        {
            return None;
        }
        let area = self.ui_selection();
        let page = self.preview.as_ref()?;
        native_ui::overview::Layout::new(
            self.logical,
            area,
            self.ui.toolbar(self.logical, area),
            (page.width, page.height),
            self.capturing,
        )
    }

    fn reveal_row(&mut self, row: i32) {
        let limit = (self.source.height() as i32 - self.window.height as i32).max(0);
        self.view.1 = (row - self.window.height as i32 / 2).clamp(0, limit) - self.window.y;
        self.dirty = true;
    }

    // 裁剪仅修改导出矩形，画布、原像素和标注一直使用未裁剪的页面坐标。
    fn trim_to(&mut self, top: bool, row: i32) {
        let Some(page) = self.preview.as_ref() else {
            return;
        };
        let r = self.preview_crop(page);
        let end = page.height as i32;
        let (a, b) = if top {
            (row.clamp(0, r.bottom() - 1), r.bottom())
        } else {
            (r.y, row.clamp(r.y + 1, end))
        };
        if self.capturing {
            self.live_trim.top = a;
            self.live_trim.bottom = (b < end).then_some(b);
            self.dirty = true;
        } else {
            self.selection = RectPx::new(0, a, r.width, (b - a) as u32);
            self.reveal_row(if top { a } else { b });
        }
    }

    fn press_overview(&mut self, position: (f64, f64)) -> bool {
        if self.ui.menu.is_some() {
            return false;
        }
        let Some(layout) = self.overview().filter(|l| l.panel.contains(position)) else {
            return false;
        };
        let Some(page) = self.preview.as_ref() else {
            return false;
        };
        let crop = self.preview_crop(page);
        let height = page.height;
        if !self.capturing {
            self.commit_pending();
            self.clear_ocr();
            self.pick(None);
        }
        self.ui.pressed = None;
        if layout.reset.contains(position) {
            if self.capturing {
                self.live_trim = LiveTrim::default();
            } else {
                self.selection = self.bounds();
            }
        } else if self.capturing
            && self.live_trim.bottom.is_some()
            && layout.follow().contains(position)
        {
            self.live_trim.bottom = None;
        } else if let Some(top) = layout.edge(position, crop, height) {
            self.pointer_drag = Some(PointerDrag::Trim {
                top,
                start: position.1,
                origin: if top { crop.y } else { crop.bottom() },
                ratio: height as f64 / layout.image.height as f64,
            });
        } else if self.canvas && layout.image.contains(position) {
            self.reveal_row(layout.row(position.1, height));
        }
        self.dirty = true;
        true
    }

    /// 指针进入表面。
    pub fn pointer_enter(&mut self, position: (f64, f64)) {
        if self.export_pending.is_some() {
            return;
        }
        self.ui.pointer = position;
        if self.hovered && !self.ui.editing && self.pointer_drag.is_none() {
            self.hover_selection(position);
        }
        self.dirty = true;
    }

    pub fn pointer_leave(&mut self) {
        self.pending_motion = None;
        self.hover = Default::default();
        self.nudge_anchor = None;
        self.ui.pointer = (-1.0, -1.0);
        self.dirty = true;
    }

    pub fn pointer_motion(&mut self, position: (f64, f64)) {
        if self.export_pending.is_some() {
            return;
        }
        let previous = self.ui.pointer;
        self.ui.pointer = position;
        if let Some((x, y)) = self.nudge_anchor {
            if (x - position.0).hypot(y - position.1) <= 2. {
                return;
            }
            self.nudge_anchor = None;
            self.dirty = true;
        }
        if let Some(panel) = &mut self.ui.ocr_result {
            if panel.dragging {
                panel.drag(position);
                self.dirty = true;
                return;
            }
            self.dirty |= panel.hit(previous) != panel.hit(position);
        }
        if self.pointer_drag.is_some() {
            self.update_pointer_drag(position);
        } else if !self.ui.editing {
            self.hover_selection(position);
        } else {
            // 长图内单纯移动光标时只需更新系统指针，不必重绘页面。
            let s = self.ui_selection();
            if (!self.canvas && !self.capturing)
                || self.ui.menu.is_some()
                || self.ui.hit(self.logical, s, previous) != self.ui.hit(self.logical, s, position)
            {
                self.dirty = true;
            }
        }
    }

    /// 右键：框选阶段退出；编辑时依次提交文字、收起菜单、取消工具。
    pub fn right_press(&mut self) {
        if self.export_pending.is_some() {
            return;
        }
        if self.capturing {
            return;
        }
        if !self.ui.editing {
            self.exit = true;
        } else if self.ui.ocr_result.is_some() {
            self.clear_ocr();
        } else if self.dismiss_color() {
            // 取色和面板输入优先于正在编辑的文字。
        } else if self.text_editing {
            self.commit_pending();
        } else if self.ui.menu.is_some() {
            self.ui.menu = None;
        } else {
            self.ui.tool = 0;
        }
        self.dirty = true;
    }

    /// 滚轮：`steps` 为正表示向下。框选阶段在候选父子层级间切换；长图画布滚动视图。
    pub fn axis(&mut self, position: (f64, f64), steps: i32, logical_dy: f64) {
        if self.export_pending.is_some() {
            return;
        }
        if let Some(panel) = &mut self.ui.ocr_result {
            if panel.bounds.contains(position) || panel.dragging {
                panel.scroll_at(position, steps.saturating_mul(3));
                if panel.dragging {
                    panel.drag(position);
                }
                self.dirty = true;
                return;
            }
            if self.canvas {
                self.clear_ocr();
            }
        }
        if self.ui.menu == Some(Menu::Colors)
            && self
                .ui
                .menu_box(self.logical, self.ui_selection(), Menu::Colors)
                .contains(position)
        {
            return;
        }
        if self.canvas {
            if self.scroll_view(logical_dy) {
                // 视图移动后指针下的图像坐标变了，拖动中的标注跟着更新。
                if self.pointer_drag.is_some() {
                    self.update_pointer_drag(position);
                }
            }
            return;
        }
        if self.ui.editing {
            return;
        }
        self.poll_candidates();
        if steps != 0 && self.pointer_drag.is_none() {
            self.nudge_anchor = None;
            let point = self.to_physical(position);
            // 向上滚动扩大到父区域，向下缩小到子区域。
            let old_level = self.hover.level(self.selection);
            let next = self.hover.step(
                &self.candidates,
                point,
                self.selection,
                self.bounds(),
                -steps,
            );
            self.dirty |= old_level != self.hover.level(next);
            if next != self.selection {
                // 先滚轮再收到异步检测结果时，也要保留用户选定的层级。
                self.hovered = true;
                self.pending_motion = None;
                self.selection = next;
                self.snapped = self.selection != self.bounds();
                self.dirty = true;
            }
        }
    }

    pub fn scale(&self) -> f32 {
        self.physical.0 as f32 / self.logical.0.max(1) as f32
    }

    /// 整张图像的范围（图像物理像素）。
    pub fn bounds(&self) -> RectPx {
        RectPx::new(0, 0, self.source.width(), self.source.height())
    }

    /// 输出逻辑坐标 → 图像物理坐标。
    pub fn to_physical(&self, logical: (f64, f64)) -> (f32, f32) {
        (
            (logical.0 * self.physical.0 as f64 / self.logical.0.max(1) as f64) as f32
                + self.view.0 as f32,
            (logical.1 * self.physical.1 as f64 / self.logical.1.max(1) as f64) as f32
                + self.view.1 as f32,
        )
    }

    /// 选区在屏幕上的逻辑位置。长图画布中裁剪到屏幕内，工具栏因此始终可见。
    pub fn ui_selection(&self) -> BoxF {
        let mut rect = RectPx::new(
            self.selection.x - self.view.0,
            self.selection.y - self.view.1,
            self.selection.width,
            self.selection.height,
        );
        if self.canvas {
            rect = self.window;
        }
        native_ui::logical_selection(rect, self.physical, self.logical)
    }

    /// 记录需要重绘的图像区域；前端在下一帧取走。
    pub fn damage(&mut self, rect: Option<RectPx>) {
        if let Some(rect) = rect {
            self.damaged.push(rect);
        }
        self.dirty = true;
    }

    /// 长图画布在窗口内滚动页面；返回是否真的移动了。
    pub fn scroll_view(&mut self, logical_dy: f64) -> bool {
        if !self.canvas {
            return false;
        }
        let scale = f64::from(self.scale());
        if self.shift {
            let limit = (self.source.width() as i32 - self.window.width as i32).max(0);
            let scroll =
                (self.view.0 + self.window.x + (logical_dy * scale).round() as i32).clamp(0, limit);
            let next = scroll - self.window.x;
            if next == self.view.0 {
                return false;
            }
            self.view.0 = next;
            self.dirty = true;
            return true;
        }
        let limit = (self.source.height() as i32 - self.window.height as i32).max(0);
        let scroll =
            (self.view.1 + self.window.y + (logical_dy * scale).round() as i32).clamp(0, limit);
        let next = scroll - self.window.y;
        if next == self.view.1 {
            return false;
        }
        self.view.1 = next;
        self.dirty = true;
        true
    }

    /// 当前可见的页面范围（图像坐标）。
    pub fn visible(&self) -> RectPx {
        if !self.canvas {
            return self.selection;
        }
        RectPx::new(
            self.window.x + self.view.0,
            self.window.y + self.view.1,
            self.window.width,
            self.window.height,
        )
    }

    fn is_brush_tool(&self) -> bool {
        matches!(
            self.ui.tool,
            marks::PEN | marks::HIGHLIGHTER | marks::ERASER
        ) || (self.ui.tool == 8
            && self.ui.effect_shape() == babry_hud_protocol::HUD_EFFECT_SHAPE_BRUSH)
    }

    fn allow_mark_interaction(&self) -> bool {
        self.ui.editing && !self.capturing && !self.is_brush_tool()
    }

    pub fn active_text_mark(&self) -> Option<&Mark> {
        if let Some((index, _)) = self.editing_mark.as_ref() {
            self.marks.get(*index)
        } else {
            self.pending.as_ref()
        }
    }

    fn clamp_text_cursor(text: &str, cursor: usize) -> usize {
        let mut c = cursor.min(text.len());
        while c > 0 && !text.is_char_boundary(c) {
            c -= 1;
        }
        c
    }

    fn text_cursor_at(&mut self, mark: &Mark, physical: (f32, f32)) -> usize {
        let (rx, ry) = if mark.angle == 0.0 {
            physical
        } else {
            marks::rotate_point(physical, -mark.angle, mark.center())
        };
        let (mut best_idx, mut best_dist) = (0usize, f32::MAX);
        for idx in mark
            .text
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(mark.text.len()))
        {
            let (_, _, cx, cy) =
                self.fonts
                    .measure(&mark.text[..idx], mark.font_size, mark.text_width);
            let dist = (ry - (mark.y1 + cy + mark.font_size * 0.6)).abs() * 4.0
                + (rx - (mark.x1 + cx)).abs();
            if dist < best_dist {
                best_dist = dist;
                best_idx = idx;
            }
        }
        best_idx
    }

    /// 在当前文字光标位置插入文本并刷新排版与脏区。
    pub fn insert_text(&mut self, text: &str) {
        if !self.text_editing || text.is_empty() {
            return;
        }
        let cursor = self.text_cursor;
        let mut inserted_len = 0;
        self.refresh_text(|mark| {
            let at = Self::clamp_text_cursor(&mark.text, cursor);
            mark.text.insert_str(at, text);
            inserted_len = at + text.len();
        });
        self.text_cursor = inserted_len;
    }

    /// 绘制前将输入法预编辑文字临时插入光标处，返回 `(offset, len)` 供绘制后还原。
    pub fn insert_preedit_for_draw(&mut self) -> Option<(usize, usize)> {
        if !self.text_editing || self.preedit.is_empty() {
            return None;
        }
        let preedit = self.preedit.clone();
        let cursor = self.text_cursor;
        let mark = if let Some((index, _)) = self.editing_mark.as_ref() {
            self.marks.get_mut(*index)?
        } else {
            self.pending.as_mut()?
        };
        let at = Self::clamp_text_cursor(&mark.text, cursor);
        mark.text.insert_str(at, &preedit);
        Some((at, preedit.len()))
    }

    /// 绘制后移除临时插入的预编辑文字，保持标注历史纯净。
    pub fn remove_preedit_after_draw(&mut self, inserted: Option<(usize, usize)>) {
        let Some((at, len)) = inserted else {
            return;
        };
        let mark = if let Some((index, _)) = self.editing_mark.as_ref() {
            self.marks.get_mut(*index)
        } else {
            self.pending.as_mut()
        };
        if let Some(mark) = mark
            && at + len <= mark.text.len()
            && mark.text.is_char_boundary(at)
            && mark.text.is_char_boundary(at + len)
        {
            mark.text.replace_range(at..at + len, "");
        }
    }

    pub fn caret_rect(&mut self) -> Option<RectPx> {
        if !self.text_editing {
            return None;
        }
        let cursor = self.text_cursor;
        let (x1, y1, font_size, text_width, angle, center, prefix) = {
            let mark = self.active_text_mark()?;
            let at = Self::clamp_text_cursor(&mark.text, cursor);
            let prefix: Cow<'_, str> = if self.preedit.is_empty() {
                Cow::Owned(mark.text[..at].to_owned())
            } else {
                let mut s = String::with_capacity(at + self.preedit.len());
                s.push_str(&mark.text[..at]);
                s.push_str(&self.preedit);
                Cow::Owned(s)
            };
            (
                mark.x1,
                mark.y1,
                mark.font_size,
                mark.text_width,
                mark.angle,
                mark.center(),
                prefix.into_owned(),
            )
        };
        let (_, _, cx, cy) = self.fonts.measure(&prefix, font_size, text_width);
        let (mut px, mut py) = (x1 + cx, y1 + cy);
        if angle != 0.0 {
            (px, py) = marks::rotate_point((px, py), angle, center);
        }
        Some(RectPx::new(
            px.round() as i32,
            py.round() as i32,
            2,
            (font_size * 1.25).ceil() as u32,
        ))
    }

    pub fn update_next_number(&mut self) {
        self.ui.next_number = self
            .marks
            .iter()
            .filter(|m| m.kind == marks::NUMBER)
            .count() as u32
            + 1;
    }

    /// 提交正在编辑的文字或尚未松开的标注；空文字和零尺寸图形直接丢弃。
    pub fn commit_pending(&mut self) {
        if let Some((index, before)) = self.editing_mark.take() {
            self.text_editing = false;
            self.preedit.clear();
            self.text_cursor = 0;
            let Some(current) = self.marks.get_mut(index) else {
                return;
            };
            let old = before.bounds();
            if current.text.trim().is_empty() {
                current.text.clear();
                current.extent = (0.0, 0.0);
            }
            let after = current.bounds();
            let changed = *current != *before;
            let can_pick = current.movable() && self.allow_mark_interaction();
            let damage = match (old, after) {
                (Some(a), Some(b)) => Some(marks::union(Some(a), b)),
                (a, b) => a.or(b),
            };
            self.damage_history(index, damage);
            if changed {
                self.edits.push(Edit::Transform { index, before });
                self.redo.clear();
            }
            if can_pick {
                self.pick(Some(index));
            }
            self.dirty = true;
            return;
        }
        self.text_editing = false;
        self.preedit.clear();
        self.text_cursor = 0;
        let Some(mark) = self.pending.take() else {
            return;
        };
        let empty = match mark.kind {
            marks::TEXT => mark.text.trim().is_empty(),
            marks::RECTANGLE | marks::SQUARE | marks::CIRCLE | marks::LINE | marks::ARROW => {
                (mark.x2 - mark.x1).abs() < 2.0 && (mark.y2 - mark.y1).abs() < 2.0
            }
            k if marks::is_effect_shape(k) => {
                (mark.x2 - mark.x1).abs() < 2.0 && (mark.y2 - mark.y1).abs() < 2.0
            }
            _ => false,
        };
        if empty {
            self.damage(mark.bounds());
            return;
        }
        let mut mark = mark;
        if mark.preview {
            mark.preview = false;
            self.damage(mark.bounds());
        }
        if !matches!(mark.kind, marks::ERASER) && !marks::is_effect(mark.kind) {
            self.ui.picker.remember(mark.color);
        }
        let auto_pick =
            mark.movable() && !marks::is_brush(mark.kind) && self.allow_mark_interaction();
        self.marks.push(mark);
        let idx = self.marks.len() - 1;
        self.edits.push(Edit::Add);
        self.redo.clear();
        self.update_next_number();
        if auto_pick {
            self.pick(Some(idx));
        }
        self.dirty = true;
    }

    /// 平移一条已提交的标注并重绘新旧范围。
    pub fn shift_mark(&mut self, index: usize, dx: f32, dy: f32) {
        let Some(mark) = self.marks.get_mut(index) else {
            return;
        };
        let before = mark.bounds();
        mark.translate(dx, dy);
        let after = mark.bounds();
        let damage = match (before, after) {
            (Some(a), Some(b)) => Some(marks::union(Some(a), b)),
            (a, b) => a.or(b),
        };
        self.damage_history(index, damage);
    }

    fn damage_history(&mut self, index: usize, mut damage: Option<RectPx>) {
        self.history_epoch = self.history_epoch.wrapping_add(1);
        // 后画的效果可能采样到变化点，即使其路径没有覆盖变化点。逐层传播，
        // 保证重叠马赛克/模糊在移位、缩放和撤销后都不会留下过期像素。
        for mark in &self.marks[index + 1..] {
            if marks::effect_dependency(mark)
                .zip(damage)
                .is_some_and(|(sample, changed)| marks::intersect(sample, changed).is_some())
                && let Some(bounds) = mark.bounds()
            {
                damage = Some(marks::union(damage, bounds));
            }
        }
        self.damage(damage);
    }

    /// 选中框（仅显示用的 `FRAME` 标注）：非画笔工具下选中标注时出现。
    pub fn frame_mark(&self) -> Option<Mark> {
        if !self.allow_mark_interaction() || self.text_editing {
            return None;
        }
        let mark = self.marks.get(self.picked?)?;
        let scale = self.scale();
        let stroke = match mark.kind {
            marks::HIGHLIGHTER => mark.width.saturating_mul(3).clamp(6, 4096) as f32 / 2.0,
            marks::ARROW => (mark.width.max(1) as f32 * 4.0).max(14.0) / 2.0,
            k if k == marks::LINE || marks::is_brush(k) => mark.width.max(1) as f32 / 2.0,
            _ => 0.0,
        };
        let pad = stroke + 6.0 * scale;
        let (l, t, r, b) = mark.geometry();
        let mut frame = Mark::new(marks::FRAME, l - pad, t - pad, [0; 4], 1);
        frame.x2 = r + pad;
        frame.y2 = b + pad;
        // `width` 为旋转手柄外伸长度，`font_size` 为控制点半边长。
        frame.width = (28.0 * scale).round() as u32;
        frame.font_size = 5.0 * scale;
        frame.angle = mark.angle;
        Some(frame)
    }

    fn damage_frame(&mut self) {
        let bounds = self.frame_mark().and_then(|frame| frame.bounds());
        self.damage(bounds);
    }

    /// 改变选中的标注，并重绘新旧选中框。
    pub fn pick(&mut self, index: Option<usize>) {
        if self.picked == index {
            return;
        }
        self.damage_frame();
        self.picked = index;
        self.damage_frame();
        self.dirty = true;
    }

    /// 指针（逻辑坐标）下的选中框控制点。
    pub fn handle_at(&self, position: (f64, f64)) -> Option<(usize, Handle)> {
        let frame = self.frame_mark()?;
        let index = self.picked?;
        let center = ((frame.x1 + frame.x2) / 2.0, (frame.y1 + frame.y2) / 2.0);
        let p = marks::rotate_point(self.to_physical(position), -frame.angle, center);
        let reach = frame.font_size * 2.0;
        let knob = (center.0, frame.y1 - frame.width as f32);
        if (p.0 - knob.0).hypot(p.1 - knob.1) <= reach * 1.2 {
            return Some((index, Handle::Rotate));
        }
        let corners = [
            (frame.x1, frame.y1),
            (frame.x2, frame.y1),
            (frame.x1, frame.y2),
            (frame.x2, frame.y2),
        ];
        corners
            .iter()
            .position(|c| (p.0 - c.0).abs() <= reach && (p.1 - c.1).abs() <= reach)
            .map(|corner| (index, Handle::Scale(corner as u8)))
    }

    /// 绘制前把正在绘制的标注和选中框临时追加到 `marks` 末尾；
    /// 返回值交给 `pop_overlay` 还原。
    pub fn push_overlay(&mut self) -> OverlayGuard {
        let committed = self.marks.len();
        // 选中框不属于最终图像，也不应该被模糊笔刷采样。
        let pending = self.pending.take();
        let has_pending = pending.is_some();
        self.marks.extend(pending);
        let frame = self.frame_mark();
        let has_frame = frame.is_some();
        self.marks.extend(frame);
        OverlayGuard {
            committed,
            pending: has_pending,
            frame: has_frame,
        }
    }

    pub fn pop_overlay(&mut self, guard: OverlayGuard) {
        if guard.frame {
            self.marks.pop();
        }
        if guard.pending {
            self.pending = self.marks.pop();
        }
        debug_assert_eq!(self.marks.len(), guard.committed);
    }

    /// 用变换后的标注替换第 `index` 条，并重绘受影响的范围（含其上的马赛克/模糊）。
    fn replace_mark(&mut self, index: usize, mark: Mark) {
        let Some(old) = self.marks.get(index).map(Mark::bounds) else {
            return;
        };
        self.damage_frame();
        let damage = match (old, mark.bounds()) {
            (Some(a), Some(b)) => Some(marks::union(Some(a), b)),
            (a, b) => a.or(b),
        };
        self.marks[index] = mark;
        self.damage_history(index, damage);
        self.damage_frame();
        self.dirty = true;
    }

    /// 最上层被 `position`（逻辑坐标）命中的可移动标注。
    pub fn mark_at(&self, position: (f64, f64)) -> Option<usize> {
        let (x, y) = self.to_physical(position);
        let tolerance = 6.0 * self.scale();
        self.marks
            .iter()
            .rposition(|mark| mark.hit(x, y, tolerance))
    }

    /// 根据当前工具选择命中的已有标注：
    /// 无工具时沿用 `mark_at`；文字工具优先命中文字本体，其次命中边框；
    /// 其他非画笔工具只命中图形边框，避免影响在框内继续绘制。
    pub fn mark_at_for_tool(&self, position: (f64, f64)) -> Option<usize> {
        if !self.allow_mark_interaction() {
            return None;
        }
        if self.ui.tool == 0 {
            return self.mark_at(position);
        }
        let (x, y) = self.to_physical(position);
        let tolerance = 6.0 * self.scale();
        if self.ui.tool == marks::TEXT
            && let Some(i) = self
                .marks
                .iter()
                .rposition(|m| m.kind == marks::TEXT && m.hit(x, y, tolerance))
        {
            return Some(i);
        }
        self.marks
            .iter()
            .rposition(|mark| mark.hit_border(x, y, tolerance))
    }

    pub fn undo(&mut self) {
        self.commit_pending();
        self.damage_frame();
        match self.edits.pop() {
            Some(Edit::Add) => {
                if let Some(mark) = self.marks.pop() {
                    self.history_epoch = self.history_epoch.wrapping_add(1);
                    self.damage(mark.bounds());
                    self.redo.push(Redo::Add(mark));
                }
            }
            Some(Edit::Move { index, dx, dy }) => {
                self.shift_mark(index, -dx, -dy);
                self.redo.push(Redo::Move { index, dx, dy });
            }
            Some(Edit::Transform { index, before }) => {
                if let Some(after) = self.marks.get(index).cloned() {
                    self.replace_mark(index, *before);
                    self.redo.push(Redo::Transform {
                        index,
                        after: Box::new(after),
                    });
                }
            }
            None => {}
        }
        self.drop_stale_pick();
        self.update_next_number();
    }

    /// 撤销新增后选中的标注可能已不存在。
    fn drop_stale_pick(&mut self) {
        if self.picked.is_some_and(|index| index >= self.marks.len()) {
            self.picked = None;
        }
        self.dirty = true;
    }

    pub fn redo(&mut self) {
        self.commit_pending();
        self.damage_frame();
        match self.redo.pop() {
            Some(Redo::Add(mark)) => {
                self.damage(mark.bounds());
                self.marks.push(mark);
                self.edits.push(Edit::Add);
            }
            Some(Redo::Move { index, dx, dy }) => {
                self.shift_mark(index, dx, dy);
                self.edits.push(Edit::Move { index, dx, dy });
            }
            Some(Redo::Transform { index, after }) => {
                if let Some(before) = self.marks.get(index).cloned() {
                    self.replace_mark(index, *after);
                    self.edits.push(Edit::Transform {
                        index,
                        before: Box::new(before),
                    });
                }
            }
            None => {}
        }
        self.drop_stale_pick();
        self.update_next_number();
    }

    pub fn begin_mark(&mut self, position: (f64, f64)) {
        let (x, y) = self.to_physical(position);
        let scale = self.scale();
        let kind = match self.ui.tool {
            8 => {
                let is_blur = self.ui.effect_is_blur();
                match (is_blur, self.ui.effect_shape()) {
                    (false, babry_hud_protocol::HUD_EFFECT_SHAPE_RECT) => marks::MOSAIC_RECT,
                    (false, babry_hud_protocol::HUD_EFFECT_SHAPE_SQUARE) => marks::MOSAIC_SQUARE,
                    (false, babry_hud_protocol::HUD_EFFECT_SHAPE_CIRCLE) => marks::MOSAIC_CIRCLE,
                    (false, babry_hud_protocol::HUD_EFFECT_SHAPE_ELLIPSE) => marks::MOSAIC_ELLIPSE,
                    (true, babry_hud_protocol::HUD_EFFECT_SHAPE_RECT) => marks::BLUR_RECT,
                    (true, babry_hud_protocol::HUD_EFFECT_SHAPE_SQUARE) => marks::BLUR_SQUARE,
                    (true, babry_hud_protocol::HUD_EFFECT_SHAPE_CIRCLE) => marks::BLUR_CIRCLE,
                    (true, babry_hud_protocol::HUD_EFFECT_SHAPE_ELLIPSE) => marks::BLUR_ELLIPSE,
                    (true, _) => marks::BLUR,
                    (false, _) => marks::MOSAIC,
                }
            }
            tool => tool,
        };
        if kind == marks::TEXT {
            self.begin_text(x, y);
            return;
        }
        let width = ((self.ui.value() as f32 * scale).round() as u32).max(1);
        let mut mark = Mark::new(kind, x, y, self.ui.color, width);
        mark.strength = self.ui.active_strength();
        mark.preview = marks::is_effect_shape(kind);
        if kind == marks::NUMBER {
            mark.number = self.ui.next_number;
            mark.font_size = self.ui.tool_value(ToolSlot::Number) as f32 * scale;
        }
        let bounds = mark.bounds();
        if self.trace_strokes {
            eprintln!(
                "babry: 笔迹开始 tool={kind} at=({x:.1},{y:.1}), history={}",
                self.marks.len()
            );
        }
        self.pending = Some(mark);
        self.pointer_drag = Some(PointerDrag::Mark);
        self.damage(bounds);
    }

    pub fn update_mark(&mut self, position: (f64, f64)) {
        let (x, y) = self.to_physical(position);
        // 长图画布只能画在当前可见的那一段里。
        let s = self.visible();
        let x = x.clamp(s.x as f32, (s.right() - 1) as f32);
        let y = y.clamp(s.y as f32, (s.bottom() - 1) as f32);
        let shift = self.shift;
        let Some(mark) = self.pending.as_mut() else {
            return;
        };
        let brush = marks::is_brush(mark.kind);
        let before = if brush { None } else { mark.bounds() };
        let last = mark.points.last().copied();
        if mark.kind == marks::NUMBER {
            mark.x1 = x;
            mark.y1 = y;
        } else if matches!(mark.kind, marks::LINE | marks::ARROW) && shift {
            // 按住 Shift 时直线和箭头吸附到 45° 的整数倍。
            let (dx, dy) = (x - mark.x1, y - mark.y1);
            let angle =
                (dy.atan2(dx) / std::f32::consts::FRAC_PI_4).round() * std::f32::consts::FRAC_PI_4;
            let length = dx.hypot(dy);
            mark.update(
                mark.x1 + angle.cos() * length,
                mark.y1 + angle.sin() * length,
            );
        } else if matches!(
            mark.kind,
            marks::RECTANGLE
                | marks::MOSAIC_RECT
                | marks::BLUR_RECT
                | marks::MOSAIC_ELLIPSE
                | marks::BLUR_ELLIPSE
        ) && shift
        {
            // 按住 Shift 时矩形/椭圆约束为 1:1 正方形/正圆。
            let (dx, dy) = (x - mark.x1, y - mark.y1);
            let side = dx.abs().min(dy.abs());
            mark.update(
                mark.x1 + side.copysign(dx),
                mark.y1 + side.copysign(dy),
            );
        } else {
            mark.update(x, y);
        }
        // 画笔类只重绘新线段经过的瓦片；图形需要同时清除旧轮廓。
        let damage = if brush {
            if mark.points.last().copied() == last {
                return;
            }
            let (lx, ly) = last.unwrap_or((x, y));
            let pad = mark.stroke_width() * 0.5 + 3.0;
            let left = (lx.min(x) - pad).floor() as i32;
            let top = (ly.min(y) - pad).floor() as i32;
            let right = (lx.max(x) + pad).ceil() as i32;
            let bottom = (ly.max(y) + pad).ceil() as i32;
            Some(RectPx::new(
                left,
                top,
                (right - left) as u32,
                (bottom - top) as u32,
            ))
        } else {
            match (before, mark.bounds()) {
                (Some(a), Some(b)) => Some(marks::union(Some(a), b)),
                (a, b) => a.or(b),
            }
        };
        self.damage(damage);
    }

    pub fn begin_text(&mut self, x: f32, y: f32) {
        self.commit_pending();
        self.pick(None);
        let scale = self.scale();
        let mut mark = Mark::new(marks::TEXT, x, y, self.ui.color, 1);
        mark.font_size = self.ui.tool_value(ToolSlot::Text) as f32 * scale;
        mark.text_width = (self.selection.right() as f32 - x).max(mark.font_size);
        self.pending = Some(mark);
        self.editing_mark = None;
        self.text_cursor = 0;
        self.text_editing = true;
        self.refresh_text(|_| {});
    }

    /// 进入已提交文字标注的二次编辑模式。
    pub fn edit_existing_text(&mut self, index: usize, click_pos: Option<(f64, f64)>) {
        if !self
            .marks
            .get(index)
            .is_some_and(|m| m.kind == marks::TEXT && m.movable())
        {
            return;
        }
        self.commit_pending();
        self.pick(None);
        let Some(before) = self.marks.get(index).cloned() else {
            return;
        };
        let scale = self.scale().max(0.01);
        self.ui.tool = marks::TEXT;
        self.ui.color = before.color;
        self.ui.set_tool_value(
            ToolSlot::Text,
            (before.font_size / scale).round().max(1.0) as u32,
        );
        let mut mark_snapshot = before.clone();
        if let Some(mark) = self.marks.get_mut(index)
            && mark.text_width.is_finite()
        {
            mark.text_width = mark
                .text_width
                .max((self.selection.right() as f32 - mark.x1).max(mark.font_size));
            mark_snapshot = mark.clone();
        }
        self.editing_mark = Some((index, Box::new(before)));
        self.text_editing = true;
        self.preedit.clear();
        self.text_cursor = match click_pos {
            Some(pos) => self.text_cursor_at(&mark_snapshot, self.to_physical(pos)),
            None => mark_snapshot.text.len(),
        };
        self.dirty = true;
    }

    /// 修改正在编辑的文字并重新测量，重绘新旧排版范围。
    pub fn refresh_text(&mut self, edit: impl FnOnce(&mut Mark)) {
        if !self.text_editing {
            return;
        }
        let cursor = self.text_cursor;
        if let Some((index, _)) = self.editing_mark.as_ref().map(|(i, _)| (*i, ())) {
            let Some(mark) = self.marks.get_mut(index) else {
                return;
            };
            let before = mark.bounds();
            edit(mark);
            let at = Self::clamp_text_cursor(&mark.text, cursor);
            let shown = if self.preedit.is_empty() {
                Cow::Borrowed(mark.text.as_str())
            } else {
                let mut s = String::with_capacity(mark.text.len() + self.preedit.len());
                s.push_str(&mark.text[..at]);
                s.push_str(&self.preedit);
                s.push_str(&mark.text[at..]);
                Cow::Owned(s)
            };
            let (w, h, _, _) = self.fonts.measure(&shown, mark.font_size, mark.text_width);
            mark.extent = (w, h);
            let after = mark.bounds();
            let damage = match (before, after) {
                (Some(a), Some(b)) => Some(marks::union(Some(a), b)),
                (a, b) => a.or(b),
            };
            self.damage_history(index, damage);
            return;
        }
        let Some(mark) = self.pending.as_mut() else {
            return;
        };
        let before = mark.bounds();
        edit(mark);
        let at = Self::clamp_text_cursor(&mark.text, cursor);
        let shown = if self.preedit.is_empty() {
            Cow::Borrowed(mark.text.as_str())
        } else {
            let mut s = String::with_capacity(mark.text.len() + self.preedit.len());
            s.push_str(&mark.text[..at]);
            s.push_str(&self.preedit);
            s.push_str(&mark.text[at..]);
            Cow::Owned(s)
        };
        let (w, h, _, _) = self.fonts.measure(&shown, mark.font_size, mark.text_width);
        mark.extent = (w, h);
        let after = mark.bounds();
        let damage = match (before, after) {
            (Some(a), Some(b)) => Some(marks::union(Some(a), b)),
            (a, b) => a.or(b),
        };
        self.damage(damage);
    }

    pub fn export_to(&mut self, path: &std::path::Path) -> Result<(), String> {
        self.commit_pending();
        let format = config::ImageFormat::from_path(path).unwrap_or(self.save_format);
        export::save_file_format(
            path,
            &self.source,
            self.selection,
            &self.marks,
            &mut self.fonts,
            self.compression,
            format,
        )
    }

    fn snapshot(&mut self) -> Snapshot {
        self.commit_pending();
        Snapshot {
            source: self.source.clone(),
            selection: self.selection,
            marks: self.marks.clone(),
            fonts: self.fonts.clone(),
        }
    }

    pub fn has_animation(&self) -> bool {
        self.ui
            .ocr_result
            .as_ref()
            .is_some_and(|panel| panel.has_animation())
    }

    pub fn job_fd(&self) -> Option<RawFd> {
        self.export_pending
            .as_ref()
            .map(|j| j.ready.as_raw_fd())
            .or_else(|| self.ocr_pending.as_ref().map(|j| j.ready.as_raw_fd()))
            .or_else(|| {
                self.translate_pending
                    .as_ref()
                    .map(|j| j.ready.as_raw_fd())
            })
    }

    fn start_export(&mut self, dest: Destination) -> Result<(), String> {
        if self.export_pending.is_some() || self.capturing {
            return Ok(());
        }
        let snapshot = self.snapshot();
        let directory = self.save_dir.clone();
        let output = self.output_name.clone();
        let (format, compression, message) = match dest {
            Destination::Save => (self.save_format, self.compression, "正在保存…"),
            Destination::Copy => (config::ImageFormat::Png, png::Compression::Fast, "正在复制…"),
            Destination::Pin => (config::ImageFormat::Png, png::Compression::Fast, "正在贴图…"),
        };
        self.export_pending = Some(Job::spawn("babry-export", move || {
            snapshot.export(directory, output, dest, format, compression)
        })?);
        // 导出已确认，稍后到达的 OCR 结果不能再改写剪贴板或关闭窗口。
        self.ocr_pending = None;
        self.ui.ocr_busy = false;
        self.ui.error = None;
        self.ui.set_notice(message, NoticeKind::Info, None);
        self.dirty = true;
        Ok(())
    }

    pub fn save(&mut self) -> Result<(), String> {
        self.start_export(Destination::Save)
    }

    pub fn copy(&mut self) -> Result<(), String> {
        self.start_export(Destination::Copy)
    }

    pub fn pin(&mut self) -> Result<(), String> {
        self.start_export(Destination::Pin)
    }

    pub fn report(&mut self, result: Result<(), String>) {
        if let Err(error) = result {
            self.ui.error = Some(error);
            self.dirty = true;
        }
    }

    pub fn update_pointer_drag(&mut self, position: (f64, f64)) {
        let Some(drag) = self.pointer_drag else {
            return;
        };
        let physical = self.to_physical(position);
        let (w, h) = (self.source.width() as i32, self.source.height() as i32);
        match drag {
            PointerDrag::Trim {
                top,
                start,
                origin,
                ratio,
            } => {
                self.trim_to(
                    top,
                    origin.saturating_add(((position.1 - start) * ratio).round() as i32),
                );
            }
            PointerDrag::Select { start } => {
                self.snapped = false;
                self.clear_ocr();
                if (start.0 - position.0)
                    .abs()
                    .max((start.1 - position.1).abs())
                    < 3.0
                {
                    return;
                }
                let a = self.to_physical(start);
                let left = a.0.min(physical.0).round().clamp(0.0, w as f32) as i32;
                let top = a.1.min(physical.1).round().clamp(0.0, h as f32) as i32;
                let right = a.0.max(physical.0).round().clamp(left as f32, w as f32) as i32;
                let bottom = a.1.max(physical.1).round().clamp(top as f32, h as f32) as i32;
                self.selection =
                    RectPx::new(left, top, (right - left) as u32, (bottom - top) as u32);
            }
            PointerDrag::Move { start, origin } => {
                self.snapped = false;
                self.clear_ocr();
                let start = self.to_physical(start);
                let x = (origin.x as f32 + physical.0 - start.0).round() as i32;
                let y = (origin.y as f32 + physical.1 - start.1).round() as i32;
                self.selection = RectPx::new(
                    x.clamp(0, (w - origin.width as i32).max(0)),
                    y.clamp(0, (h - origin.height as i32).max(0)),
                    origin.width,
                    origin.height,
                );
            }
            PointerDrag::Resize {
                start,
                origin,
                edge,
            } => {
                self.snapped = false;
                self.clear_ocr();
                let start = self.to_physical(start);
                let dx = (physical.0 - start.0).round() as i32;
                let dy = (physical.1 - start.1).round() as i32;
                let (mut left, mut top) = (origin.x, origin.y);
                let (mut right, mut bottom) = (origin.right(), origin.bottom());
                // 拖过对边时翻转，而不是卡在 3 像素。
                if matches!(edge, 1 | 5 | 8) {
                    left = (left + dx).clamp(0, w);
                }
                if matches!(edge, 2 | 5 | 6) {
                    top = (top + dy).clamp(0, h);
                }
                if matches!(edge, 3 | 6 | 7) {
                    right = (right + dx).clamp(0, w);
                }
                if matches!(edge, 4 | 7 | 8) {
                    bottom = (bottom + dy).clamp(0, h);
                }
                // 对边恰好贴住屏幕末端时，最后一像素也必须留在图内。
                let l = left.min(right).min(w - 1);
                let t = top.min(bottom).min(h - 1);
                let r = left.max(right).max(l + 1);
                let b = top.max(bottom).max(t + 1);
                self.selection = RectPx::new(l, t, (r - l) as u32, (b - t) as u32);
            }
            PointerDrag::Mark => self.update_mark(position),
            PointerDrag::MoveMark {
                index,
                last,
                moved,
                edit_on_click,
            } => {
                let (dx, dy) = (physical.0 - last.0, physical.1 - last.1);
                if edit_on_click
                    && moved == (0.0, 0.0)
                    && dx.hypot(dy) < 3.0 * self.scale()
                {
                    return;
                }
                if dx != 0.0 || dy != 0.0 {
                    self.damage_frame();
                    self.shift_mark(index, dx, dy);
                    self.damage_frame();
                    self.pointer_drag = Some(PointerDrag::MoveMark {
                        index,
                        last: physical,
                        moved: (moved.0 + dx, moved.1 + dy),
                        edit_on_click,
                    });
                }
            }
            PointerDrag::MoveEditingText { start, last, moved } => {
                if moved == (0.0, 0.0)
                    && (position.0 - start.0).hypot(position.1 - start.1) < 3.0
                {
                    return;
                }
                let (dx, dy) = (physical.0 - last.0, physical.1 - last.1);
                if dx != 0.0 || dy != 0.0 {
                    if let Some((index, _)) = self.editing_mark.as_ref().map(|(i, _)| (*i, ())) {
                        self.shift_mark(index, dx, dy);
                    } else if let Some(mark) = self.pending.as_mut() {
                        let before = mark.bounds();
                        mark.translate(dx, dy);
                        let after = mark.bounds();
                        let damage = match (before, after) {
                            (Some(a), Some(b)) => Some(marks::union(Some(a), b)),
                            (a, b) => a.or(b),
                        };
                        self.damage(damage);
                    }
                    self.pointer_drag = Some(PointerDrag::MoveEditingText {
                        start,
                        last: physical,
                        moved: (moved.0 + dx, moved.1 + dy),
                    });
                }
            }
            PointerDrag::TransformMark {
                index,
                handle,
                center,
                start,
            } => {
                let Some(mut mark) = self.transform_origin.clone() else {
                    return;
                };
                let (dx, dy) = (physical.0 - center.0, physical.1 - center.1);
                match handle {
                    Handle::Scale(_) => {
                        let factor = (dx.hypot(dy) / start.max(1.0)).clamp(0.05, 20.0);
                        mark.scale_about(factor, center);
                    }
                    Handle::Rotate => {
                        let mut delta = dy.atan2(dx) - start;
                        if self.shift {
                            // Shift：最终角度吸附到 15° 的整数倍。
                            let step = 15f32.to_radians();
                            let target = ((mark.angle + delta) / step).round() * step;
                            delta = target - mark.angle;
                        }
                        mark.rotate_about(delta, center);
                    }
                }
                self.replace_mark(index, mark);
            }
            PointerDrag::Toolbar { offset } => {
                let screen = self.logical;
                let b = self.ui.toolbar(screen, self.ui_selection());
                self.ui.toolbar_position = Some((
                    (position.0 - offset.0)
                        .clamp(0.0, (screen.0 as f64 - f64::from(b.width)).max(0.0))
                        as f32,
                    (position.1 - offset.1)
                        .clamp(0.0, (screen.1 as f64 - f64::from(b.height) - 8.0).max(0.0))
                        as f32,
                ));
            }
            PointerDrag::AfterPicker(start) => {
                if (start.0 - position.0).hypot(start.1 - position.1) >= 2. {
                    self.begin_mark(start);
                    self.update_mark(position);
                }
            }
            PointerDrag::Color(track) => {
                let b = self
                    .ui
                    .menu_box(self.logical, self.ui_selection(), Menu::Colors);
                self.ui.adjust_color(b, track, position);
                self.apply_text_style();
            }
            PointerDrag::Slider { strength } => {
                let before = self.ui.tool_value(ToolSlot::Text);
                self.ui
                    .slider(self.logical, self.ui_selection(), position, strength);
                if before != self.ui.tool_value(ToolSlot::Text) {
                    self.apply_text_style();
                }
            }
        }
        self.dirty = true;
    }

    /// 字号和颜色变化实时作用于正在编辑的文字。
    pub fn apply_text_style(&mut self) {
        let size = self.ui.tool_value(ToolSlot::Text) as f32 * self.scale();
        let color = self.ui.color;
        self.refresh_text(|mark| {
            mark.font_size = size;
            mark.color = color;
        });
    }

    pub fn finish_number_input(&mut self) {
        if let Some((strength, value)) = self.ui.number_input.take()
            && let Ok(value) = value.parse::<u32>()
        {
            if strength {
                self.ui.set_strength(value);
            } else {
                self.ui.set_value(value);
                self.apply_text_style();
            }
        }
        self.dirty = true;
    }

    fn finish_color_input(&mut self) {
        match self.ui.finish_color_input() {
            Ok(()) => self.apply_text_style(),
            Err(e) => self
                .ui
                .set_notice(e, NoticeKind::Error, Some(Duration::from_secs(2))),
        }
    }

    fn dismiss_color(&mut self) -> bool {
        if self.ui.picker.sampling {
            self.ui.picker.sampling = false;
            self.ui.menu = Some(Menu::Colors);
        } else if self.ui.menu == Some(Menu::Colors) {
            self.ui.menu = None;
        } else {
            return false;
        }
        self.ui.picker.input = None;
        self.ui.pressed = None;
        if matches!(self.pointer_drag, Some(PointerDrag::Color(_))) {
            self.pointer_drag = None;
        }
        true
    }

    fn picker_action(&mut self, pick: Pick) {
        match pick {
            Pick::Tab(custom) => self.ui.picker.custom = custom,
            Pick::Swatch(i) => self.ui.set_rgb(native_ui::SWATCHES[i]),
            Pick::Recent(i) => {
                if let Some(&c) = self.ui.picker.recent.get(i) {
                    self.ui.set_rgb(c)
                }
            }
            Pick::Input(field) => self.ui.picker.input = Some((field, String::new())),
            Pick::Copy => {
                let text = format!("#{}", picker::hex(self.ui.color));
                match clipboard::copy_text(&text) {
                    Ok(()) => self.ui.set_notice(
                        format!("已复制 {text}"),
                        NoticeKind::Success,
                        Some(Duration::from_secs(1)),
                    ),
                    Err(e) => self.ui.error = Some(e),
                }
            }
            Pick::Sample => {
                self.ui.picker.sampling = true;
                self.ui.menu = None;
            }
            Pick::Adjust(_) | Pick::Background => {}
        }
        self.apply_text_style();
    }

    // 只合成指针下的一个像素，排除选区遮罩、工具栏和 OCR 辅助线。
    fn sample_color(&mut self, position: (f64, f64)) -> Result<[u8; 4], String> {
        let (x, y) = self.to_physical(position);
        let (x, y) = (x.floor() as i32, y.floor() as i32);
        let mut base = if self.canvas && !self.ui_selection().contains(position) {
            let bg = self.backdrop.as_ref().ok_or("画布外没有底图")?;
            bg.rgba((x - self.view.0) as u32, (y - self.view.1) as u32)
        } else {
            if x < 0 || y < 0 || x >= self.source.width() as i32 || y >= self.source.height() as i32
            {
                return Err("请在图像内取色".into());
            }
            let mut rgba = self.source.rgba(x as u32, y as u32);
            if self.ui_selection().contains(position)
                && (!self.marks.is_empty() || self.pending.is_some())
            {
                let mut pixel = [0; 4];
                let mut layer = tiny_skia::PixmapMut::from_bytes(&mut pixel, 1, 1).unwrap();
                let pending = self.pending.take();
                let restore = pending.is_some();
                self.marks.extend(pending);
                let result = marks::render_layer(
                    &mut layer,
                    (x, y),
                    &self.marks,
                    &self.source,
                    &mut self.fonts,
                );
                if restore {
                    self.pending = self.marks.pop();
                }
                result?;
                for (dst, src) in rgba.iter_mut().zip(pixel) {
                    *dst = src.saturating_add(
                        ((u16::from(*dst) * u16::from(255 - pixel[3]) + 127) / 255) as u8,
                    );
                }
            }
            rgba
        };
        let a = u16::from(base[3]);
        if a == 0 {
            return Err("透明像素没有可用颜色".into());
        }
        for c in &mut base[..3] {
            *c = ((u16::from(*c) * 255 + a / 2) / a).min(255) as u8;
        }
        Ok(base)
    }

    pub fn set_ui_from_action(&mut self, action: Action) {
        if self.trace_strokes {
            eprintln!("babry: 工具栏 {action:?}");
        }
        let tool_before = self.ui.tool;
        if matches!(action, Action::Tool(_)) {
            // 选用工具后不再显示选中框。
            self.pick(None);
        }
        match action {
            Action::Tool(tool) => {
                self.ui.menu = None;
                self.ui.tool = match tool {
                    2 if matches!(self.ui.tool, 2 | 4 | 5 | 13 | 14) => 0,
                    2 => self.ui.shape,
                    tool if self.ui.tool == tool => 0,
                    tool => tool,
                };
            }
            Action::Open(menu) => {
                self.ui.menu = (self.ui.menu != Some(menu)).then_some(menu);
            }
            Action::Shape(shape) => {
                self.ui.shape = shape;
                self.ui.tool = shape;
                self.ui.menu = None;
            }
            Action::Effect(effect) => {
                let keep_menu = (effect & babry_hud_protocol::HUD_EFFECT_KEEP_MENU) != 0;
                self.ui.effect = effect & !babry_hud_protocol::HUD_EFFECT_KEEP_MENU;
                self.ui.tool = 8;
                self.ui.menu = keep_menu.then_some(Menu::Effects);
            }
            Action::Picker(pick) => self.picker_action(pick),
            Action::Preset(n) => {
                if self.ui.tool == 8
                    && self.ui.effect_shape() != babry_hud_protocol::HUD_EFFECT_SHAPE_BRUSH
                {
                    self.ui.set_strength(n);
                } else {
                    self.ui.set_value(n);
                    self.apply_text_style();
                }
            }
            Action::Color(color) => {
                self.ui.set_rgb(color);
                self.ui.menu = None;
                self.apply_text_style();
            }
            Action::Undo => {
                self.ui.menu = None;
                self.undo();
            }
            Action::Redo => {
                self.ui.menu = None;
                self.redo();
            }
            Action::Ocr => {
                self.ui.menu = None;
                self.start_ocr();
            }
            Action::Save => {
                self.ui.menu = None;
                let result = self.save();
                self.report(result);
            }
            Action::Copy => {
                self.ui.menu = None;
                let result = self.copy();
                self.report(result);
            }
            Action::Pin => {
                self.ui.menu = None;
                let result = self.pin();
                self.report(result);
            }
            Action::Cancel => self.exit = true,
            // 第一次点击开始长截图，再次点击停止；长图画布中不再嵌套长截图。
            Action::Longshot if self.canvas => {
                if let Some(show) = self.ui.trim.as_mut() {
                    *show = !*show;
                }
            }
            Action::Longshot => {
                self.ui.menu = None;
                self.commit_pending();
                self.clear_ocr();
                self.longshot = Some(if self.capturing {
                    LongshotRequest::Stop
                } else {
                    LongshotRequest::Start(self.selection)
                });
            }
            Action::Dismiss | Action::Blank => self.ui.menu = None,
            Action::Grip
            | Action::Width
            | Action::Number
            | Action::Strength
            | Action::StrengthNumber => {}
        }
        // 切换工具时提交正在输入的文字并清除旧选中框。
        if self.ui.tool != tool_before && self.text_editing {
            self.commit_pending();
        }
        if self.ui.tool != tool_before || matches!(action, Action::Tool(_)) {
            self.pick(None);
        }
        self.dirty = true;
    }

    /// 画笔、荧光笔、马赛克/模糊、橡皮擦实际落笔的直径（物理像素），与 `Mark` 的
    /// 笔宽规则一致；其他工具返回 `None`。
    pub fn brush_diameter(&self) -> Option<u32> {
        let width = ((self.ui.value() as f32 * self.scale()).round() as u32).max(1);
        match self.ui.tool {
            8 if self.ui.effect_shape() != babry_hud_protocol::HUD_EFFECT_SHAPE_BRUSH => None,
            marks::PEN | marks::MOSAIC | marks::ERASER => Some(width),
            marks::HIGHLIGHTER => Some(width.saturating_mul(3).clamp(6, 4096)),
            _ => None,
        }
    }

    pub fn cursor_for(&self, position: (f64, f64)) -> Cursor {
        if !self.ui.editing || self.ui.picker.sampling {
            return Cursor::Crosshair;
        }
        if let Some(panel) = &self.ui.ocr_result {
            let hit = panel.hit(position);
            if panel.dragging || matches!(hit, Some(ReadingHit::Body | ReadingHit::TransBody)) {
                return Cursor::Text;
            }
            if panel.bounds.contains(position) {
                return Cursor::Default;
            }
        }
        if let Some(PointerDrag::Trim { top, .. }) = self.pointer_drag {
            return Cursor::Resize(if top { 2 } else { 4 });
        }
        if let Some(layout) = self.overview()
            && layout.panel.contains(position)
            && self.ui.menu.is_none()
            && let Some(page) = &self.preview
        {
            return match layout.edge(position, self.preview_crop(page), page.height) {
                Some(true) => Cursor::Resize(2),
                Some(false) => Cursor::Resize(4),
                None => Cursor::Default,
            };
        }
        if let Some(PointerDrag::Move { .. } | PointerDrag::MoveMark { .. }) = self.pointer_drag {
            return Cursor::Grabbing;
        }
        if let Some(PointerDrag::MoveEditingText { moved, .. }) = self.pointer_drag {
            return if moved != (0.0, 0.0) {
                Cursor::Grabbing
            } else {
                Cursor::Text
            };
        }
        let handle = match self.pointer_drag {
            Some(PointerDrag::TransformMark { handle, .. }) => Some(handle),
            Some(_) => None,
            None => self.handle_at(position).map(|(_, handle)| handle),
        };
        match handle {
            Some(Handle::Rotate) => return Cursor::Grabbing,
            // 左上/右下与右上/左下两组斜向箭头（选中框旋转后仍按原角显示）。
            Some(Handle::Scale(0 | 3)) => return Cursor::Resize(5),
            Some(Handle::Scale(_)) => return Cursor::Resize(6),
            None => {}
        }
        let selected = self.ui_selection();
        if self.ui.hit(self.logical, selected, position).is_some()
            && self.ui.hit(self.logical, selected, position) != Some(Action::Dismiss)
        {
            return Cursor::Default;
        }
        let edge = if self.canvas {
            0
        } else {
            selection_edge(selected, position)
        };
        match edge {
            5 => Cursor::Resize(5),
            6 => Cursor::Resize(6),
            7 => Cursor::Resize(7),
            8 => Cursor::Resize(8),
            1 => Cursor::Resize(1),
            2 => Cursor::Resize(2),
            3 => Cursor::Resize(3),
            4 => Cursor::Resize(4),
            _ if selected.contains(position) => {
                if self.text_editing
                    && self.active_text_mark().is_some_and(|m| {
                        let (x, y) = self.to_physical(position);
                        m.hit(x, y, 6.0 * self.scale())
                    })
                {
                    Cursor::Text
                } else {
                    match self.ui.tool {
                        0 if self.mark_at(position).is_some() => Cursor::Grab,
                        0 => Cursor::Move,
                        marks::TEXT => match self.mark_at_for_tool(position) {
                            Some(i) if self.marks[i].kind == marks::TEXT => Cursor::Text,
                            Some(_) => Cursor::Grab,
                            None => Cursor::Text,
                        },
                        _ if self.allow_mark_interaction()
                            && self.mark_at_for_tool(position).is_some() =>
                        {
                            Cursor::Grab
                        }
                        _ => self
                            .brush_diameter()
                            .map_or(Cursor::Crosshair, Cursor::Brush),
                    }
                }
            }
            _ => Cursor::Default,
        }
    }

    fn clear_ocr(&mut self) {
        let pending = self.ocr_pending.take().is_some();
        let trans_pending = self.translate_pending.take().is_some();
        self.translate_gen = self.translate_gen.wrapping_add(1);
        if self.ui.ocr_result.take().is_some() || pending || trans_pending {
            self.ui.ocr_busy = false;
            self.ui.notice = None;
            self.dirty = true;
        }
    }

    fn copy_text_with_policy(&mut self, text: &str, allow_close: bool) {
        match clipboard::copy_text(text) {
            Ok(()) => {
                let count = text.chars().count();
                self.ui.error = None;
                self.ui.set_notice(
                    format!("已复制 {count} 字"),
                    NoticeKind::Success,
                    Some(Duration::from_secs(2)),
                );
                if allow_close && self.ocr_config.after_copy == OcrAfterCopy::Close {
                    self.exit = true;
                }
            }
            Err(error) => {
                self.ui.notice = None;
                self.ui.error = Some(error);
            }
        }
        self.dirty = true;
    }

    fn copy_reading(&mut self) {
        let Some(text) = self.ui.ocr_result.as_ref().map(|p| p.copy_text().to_owned()) else {
            return;
        };
        self.copy_text_with_policy(&text, true);
    }

    fn copy_left_reading(&mut self, allow_close: bool) {
        let Some(text) = self
            .ui
            .ocr_result
            .as_ref()
            .map(|p| p.copy_left_text().to_owned())
        else {
            return;
        };
        self.copy_text_with_policy(&text, allow_close);
    }

    fn copy_right_reading(&mut self) {
        let Some(text) = self
            .ui
            .ocr_result
            .as_ref()
            .map(|p| p.copy_right_text().to_owned())
        else {
            return;
        };
        self.copy_text_with_policy(&text, true);
    }

    pub fn translate_available(&self) -> bool {
        self.ocr_config.is_available() && self.translate_config.is_available()
    }

    pub fn start_translate(&mut self) {
        if !self.translate_available() {
            return;
        }
        let Some(panel) = self.ui.ocr_result.as_mut() else {
            return;
        };
        let request = TranslateRequest {
            text: panel.source_text().to_owned(),
            source_lang: panel.source_lang().to_owned(),
            target_lang: panel.target_lang().to_owned(),
        };
        if request.text.trim().is_empty() {
            return;
        }
        panel.set_translate_loading();
        self.translate_gen = self.translate_gen.wrapping_add(1);
        let epoch = self.translate_gen;
        let cfg = self.translate_config.clone();
        match Job::spawn("babry-translate", move || {
            Ok((epoch, translate::run(&request, &cfg)))
        }) {
            Ok(job) => self.translate_pending = Some(job),
            Err(error) => {
                if let Some(panel) = self.ui.ocr_result.as_mut() {
                    panel.set_translate_error(error);
                }
            }
        }
        self.dirty = true;
    }

    pub fn start_ocr(&mut self) {
        if !self.ocr_config.is_available() || self.job_fd().is_some() {
            return;
        }
        self.clear_ocr();
        let snapshot = self.snapshot();
        let cfg = self.ocr_config.clone();
        let tcfg = self.translate_config.clone();
        let screen = self.logical;
        let selection = self.ui_selection();
        let toolbar = self.ui.toolbar(screen, selection);
        match Job::spawn("babry-ocr", move || {
            snapshot.recognize(cfg, tcfg, screen, selection, toolbar)
        }) {
            Ok(job) => self.ocr_pending = Some(job),
            Err(error) => return self.report(Err(error)),
        }
        self.ui.ocr_busy = true;
        self.ui.error = None;
        self.ui.set_notice("正在识别文字…", NoticeKind::Info, None);
        self.dirty = true;
    }

    pub fn poll_jobs(&mut self) {
        if self.ui.tick_notice() || self.has_animation() {
            self.dirty = true;
        }
        if let Some(result) = Job::poll(&mut self.export_pending) {
            self.ui.notice = None;
            if result.is_ok() {
                self.exit = true;
            }
            self.report(result);
            return;
        }
        if let Some(result) = Job::poll(&mut self.ocr_pending) {
            self.ui.ocr_busy = false;
            self.dirty = true;
            match result {
                Ok(None) => self.ui.set_notice(
                    "未识别到文字",
                    NoticeKind::Info,
                    Some(Duration::from_secs(3)),
                ),
                Ok(Some(panel)) => {
                    let auto_translate =
                        self.translate_available() && self.translate_config.auto_translate;
                    self.ui.ocr_result = Some(panel);
                    // 开启了自动翻译时保留浮层等待译文，不因 OCR 自动复制而提前关闭。
                    self.copy_left_reading(!auto_translate);
                    if auto_translate {
                        self.start_translate();
                    }
                }
                Err(error) => {
                    self.ui.notice = None;
                    self.ui.error = Some(error);
                }
            }
        }
        if let Some(Ok((epoch, outcome))) = Job::poll(&mut self.translate_pending)
            && epoch == self.translate_gen
            && let Some(panel) = self.ui.ocr_result.as_mut()
        {
            match outcome {
                Ok(res) => {
                    panel.set_translate_result(res.text, res.detected_source_lang, &mut self.fonts);
                }
                Err(err) => {
                    panel.set_translate_error(err);
                }
            }
            self.dirty = true;
        }
    }

    /// 非阻塞地接收后台分析结果。
    pub fn poll_candidates(&mut self) {
        let Some(receiver) = &self.candidates_pending else {
            return;
        };
        match receiver.result.try_recv() {
            Ok(candidates) => {
                self.candidates_pending = None;
                self.candidates = candidates;
                self.hover.candidates_changed();
                let motion = self.pending_motion.take();
                if self.ui.editing
                    || self.export_pending.is_some()
                    || self.pointer_drag.is_some()
                    || (self.hovered && motion.is_none())
                {
                    return;
                }
                if let Some(position) = motion {
                    self.apply_hover(position);
                } else if let Some(seed) = self
                    .candidates
                    .iter()
                    .find(|candidate| candidate.primary)
                    .or_else(|| {
                        self.candidates
                            .iter()
                            .filter(|candidate| candidate.seed)
                            .max_by_key(|candidate| {
                                u64::from(candidate.rect.width) * u64::from(candidate.rect.height)
                            })
                    })
                {
                    self.selection = seed.rect;
                    self.snapped = self.selection != self.bounds();
                    self.dirty = true;
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.candidates_pending = None;
                self.pending_motion = None;
            }
        }
    }

    pub fn hover_selection(&mut self, position: (f64, f64)) {
        if self.candidates_pending.is_some() {
            self.pending_motion = Some(position);
            self.poll_candidates();
            if self.candidates_pending.is_some() && !self.candidates.is_empty() {
                self.apply_hover(position);
            }
        } else {
            self.apply_hover(position);
        }
    }

    fn apply_hover(&mut self, position: (f64, f64)) {
        self.hovered = true;
        let point = self.to_physical(position);
        let old_level = self.hover.level(self.selection);
        let next = self.hover.hover_scaled(
            &self.candidates,
            point,
            self.selection,
            self.bounds(),
            self.scale(),
        );
        if next != self.selection || old_level != self.hover.level(next) {
            self.selection = next;
            self.snapped = !self.ui.editing && self.selection != self.bounds();
            self.dirty = true;
        }
    }

    pub fn handle_press(&mut self, position: (f64, f64)) {
        if self.export_pending.is_some() {
            return;
        }
        self.nudge_anchor = None;
        // 按下时锁住屏幕上可见的选框，不能临时换成刚到达的 CV 结果。
        self.ui.error = None;
        if let Some(panel) = &mut self.ui.ocr_result {
            if let Some(hit) = panel.hit(position) {
                if matches!(hit, ReadingHit::Body | ReadingHit::TransBody) {
                    panel.close_lang_menu();
                    panel.begin(position, self.shift);
                } else {
                    panel.pressed = Some(hit);
                }
                self.dirty = true;
                return;
            }
            if panel.close_lang_menu() {
                self.dirty = true;
                return;
            }
            self.clear_ocr();
        }
        if self.ui.picker.sampling {
            self.dismiss_color();
            match self.sample_color(position) {
                Ok(c) => {
                    self.ui.set_rgb(c);
                    self.apply_text_style();
                }
                Err(e) => self
                    .ui
                    .set_notice(e, NoticeKind::Error, Some(Duration::from_secs(2))),
            }
            self.dirty = true;
            return;
        }
        if self.ui.picker.input.is_some() {
            self.finish_color_input()
        }
        if self.ui.number_input.is_some() {
            self.finish_number_input();
        }
        let screen = self.logical;
        let selected = self.ui_selection();
        let hit = self.ui.hit(screen, selected, position);
        if hit.is_none() && self.press_overview(position) {
            return;
        }
        if self.capturing && !matches!(hit, Some(Action::Longshot | Action::Cancel | Action::Grip))
        {
            return;
        }
        if let Some(action) = hit {
            if action == Action::Dismiss
                && self.ui.menu == Some(Menu::Colors)
                && selected.contains(position)
                && !matches!(self.ui.tool, 0 | marks::TEXT | marks::NUMBER)
            {
                self.dismiss_color();
                self.pointer_drag = Some(PointerDrag::AfterPicker(position));
                self.dirty = true;
                return;
            }
            if self.ui.menu == Some(Menu::Colors)
                && !matches!(
                    action,
                    Action::Picker(_) | Action::Dismiss | Action::Open(Menu::Colors)
                )
            {
                self.ui.menu = None;
            }
            self.ui.pressed = Some(action);
            match action {
                Action::Grip => {
                    let toolbar = self.ui.toolbar(screen, selected);
                    self.pointer_drag = Some(PointerDrag::Toolbar {
                        offset: (
                            position.0 - f64::from(toolbar.x),
                            position.1 - f64::from(toolbar.y),
                        ),
                    });
                }
                Action::Picker(Pick::Adjust(track)) => {
                    self.pointer_drag = Some(PointerDrag::Color(track));
                    self.update_pointer_drag(position);
                }
                Action::Width | Action::Strength => {
                    let strength = action == Action::Strength;
                    self.pointer_drag = Some(PointerDrag::Slider { strength });
                    self.update_pointer_drag(position);
                }
                Action::Number | Action::StrengthNumber => {
                    self.ui.number_input = Some((action == Action::StrengthNumber, String::new()));
                }
                _ => {}
            }
            self.dirty = true;
            return;
        }
        if !self.ui.editing {
            self.hovered = true;
            self.pending_motion = None;
            self.snapped = false;
            // 悬停候选边缘可能恰好经过指针；框选阶段拖动必须优先手动接管，
            // 不能因此变成拉伸候选框。确认后各工具状态仍可拖边/角微调。
            self.pointer_drag = Some(PointerDrag::Select { start: position });
            return;
        }
        // 长图画布的选区固定为整张图，不能拖边或移动。
        let edge = if self.canvas {
            0
        } else {
            selection_edge(selected, position)
        };
        if self.text_editing {
            let (px, py) = self.to_physical(position);
            let tol = 6.0 * self.scale();
            if self
                .active_text_mark()
                .is_some_and(|m| m.hit(px, py, tol))
            {
                self.pointer_drag = Some(PointerDrag::MoveEditingText {
                    start: position,
                    last: (px, py),
                    moved: (0.0, 0.0),
                });
                self.dirty = true;
                return;
            }
            let was_nonempty_or_existing = self.editing_mark.is_some()
                || self
                    .pending
                    .as_ref()
                    .is_some_and(|m| !m.text.trim().is_empty());
            self.commit_pending();
            if was_nonempty_or_existing
                && selected.contains(position)
                && edge == 0
                && self.handle_at(position).is_none()
                && self.mark_at_for_tool(position).is_none()
            {
                self.dirty = true;
                return;
            }
        }
        let handle = (self.allow_mark_interaction() && !self.text_editing)
            .then(|| self.handle_at(position))
            .flatten();
        if let Some((index, handle)) = handle {
            // 选中框的控制点优先于选区边缘：缩放或旋转选中的标注。
            self.commit_pending();
            let Some(mark) = self.marks.get(index).cloned() else {
                return;
            };
            let center = mark.center();
            let p = self.to_physical(position);
            let (dx, dy) = (p.0 - center.0, p.1 - center.1);
            let start = match handle {
                Handle::Scale(_) => dx.hypot(dy),
                Handle::Rotate => dy.atan2(dx),
            };
            self.transform_origin = Some(mark);
            self.pointer_drag = Some(PointerDrag::TransformMark {
                index,
                handle,
                center,
                start,
            });
        } else if edge != 0 {
            self.commit_pending();
            self.pick(None);
            self.pointer_drag = Some(PointerDrag::Resize {
                start: position,
                origin: self.selection,
                edge,
            });
        } else if selected.contains(position)
            && let Some(index) = self.mark_at_for_tool(position)
        {
            let is_text = self.marks[index].kind == marks::TEXT;
            let double_click = is_text
                && self.last_click.is_some_and(|(at, last_idx, last_pos)| {
                    last_idx == index
                        && at.elapsed() <= Duration::from_millis(400)
                        && (last_pos.0 - position.0).hypot(last_pos.1 - position.1) <= 6.0
                });
            if double_click {
                self.last_click = None;
                self.edit_existing_text(index, Some(position));
                return;
            }
            self.last_click = is_text.then_some((Instant::now(), index, position));
            self.pick(Some(index));
            self.pointer_drag = Some(PointerDrag::MoveMark {
                index,
                last: self.to_physical(position),
                moved: (0.0, 0.0),
                edit_on_click: self.ui.tool == marks::TEXT && is_text,
            });
        } else if selected.contains(position) && self.ui.tool == 0 && !self.canvas {
            self.last_click = None;
            self.commit_pending();
            self.pick(None);
            self.pointer_drag = Some(PointerDrag::Move {
                start: position,
                origin: self.selection,
            });
        } else if selected.contains(position) {
            self.last_click = None;
            if !(self.text_editing && self.ui.tool == marks::TEXT) {
                self.commit_pending();
            }
            self.pick(None);
            self.begin_mark(position);
        } else {
            self.last_click = None;
            self.commit_pending();
            self.pick(None);
        }
        self.dirty = true;
    }

    pub fn handle_release(&mut self, position: (f64, f64)) {
        if self.export_pending.is_some() {
            return;
        }
        if let Some(panel) = &mut self.ui.ocr_result {
            if panel.dragging {
                panel.drag(position);
                panel.dragging = false;
                self.dirty = true;
                return;
            }
            if let Some(action) = panel.pressed.take() {
                if panel.hit(position) == Some(action) {
                    match action {
                        ReadingHit::Close => self.clear_ocr(),
                        ReadingHit::Copy => self.copy_left_reading(true),
                        ReadingHit::TransCopy => self.copy_right_reading(),
                        ReadingHit::Toggle => {
                            let expanded = panel.translate_expanded();
                            panel.toggle();
                            self.ui.notice = None;
                            if expanded {
                                self.start_translate();
                            }
                        }
                        ReadingHit::TranslateTrigger | ReadingHit::TransRetry => {
                            panel.close_lang_menu();
                            self.start_translate();
                        }
                        ReadingHit::TransClose => {
                            panel.collapse_translate();
                            self.translate_pending = None;
                            self.translate_gen = self.translate_gen.wrapping_add(1);
                        }
                        ReadingHit::SourceLang => panel.toggle_lang_menu(LangMenuKind::Source),
                        ReadingHit::TargetLang => panel.toggle_lang_menu(LangMenuKind::Target),
                        ReadingHit::LangOption(idx) => {
                            if let Some(is_target) = panel.pick_lang_option(idx) {
                                if is_target {
                                    let lang = panel.target_lang().to_owned();
                                    self.translate_config.target_lang = lang.clone();
                                    let _ = config::persist_translate_target_lang(&lang);
                                } else {
                                    self.translate_config.source_lang =
                                        panel.source_lang().to_owned();
                                }
                                self.start_translate();
                            }
                        }
                        _ => {}
                    }
                }
                self.dirty = true;
                return;
            }
        }
        self.update_pointer_drag(position);
        let drag = self.pointer_drag.take();
        if let Some(action) = self.ui.pressed.take() {
            if !matches!(
                drag,
                Some(
                    PointerDrag::Toolbar { .. }
                        | PointerDrag::Slider { .. }
                        | PointerDrag::Color(_)
                )
            ) && self.ui.hit(self.logical, self.ui_selection(), position) == Some(action)
            {
                self.set_ui_from_action(action);
            }
        } else if matches!(drag, Some(PointerDrag::Mark)) {
            self.commit_pending();
        } else if let Some(PointerDrag::MoveMark {
            index,
            moved,
            edit_on_click,
            ..
        }) = drag
        {
            if moved.0 != 0.0 || moved.1 != 0.0 {
                self.edits.push(Edit::Move {
                    index,
                    dx: moved.0,
                    dy: moved.1,
                });
                self.redo.clear();
            } else if edit_on_click {
                self.last_click = None;
                self.edit_existing_text(index, Some(position));
            }
        } else if let Some(PointerDrag::MoveEditingText { moved, .. }) = drag {
            if moved.0 == 0.0
                && moved.1 == 0.0
                && let Some(mark) = self.active_text_mark().cloned()
            {
                self.text_cursor = self.text_cursor_at(&mark, self.to_physical(position));
                self.dirty = true;
            }
        } else if let Some(PointerDrag::TransformMark { index, .. }) = drag {
            if let Some(before) = self.transform_origin.take()
                && self.marks.get(index).is_some_and(|after| *after != before)
            {
                self.edits.push(Edit::Transform {
                    index,
                    before: Box::new(before),
                });
                self.redo.clear();
            }
        } else if matches!(
            drag,
            Some(PointerDrag::Select { .. } | PointerDrag::Resize { .. })
        ) && self.selection.width > 0
            && self.selection.height > 0
        {
            // 对已经调好的窄选区，点击也可确认。新拖出的框仍排除误触。
            let click = matches!(drag,Some(PointerDrag::Select{start}) if
                (start.0-position.0).abs().max((start.1-position.1).abs()) < 3.);
            if click || (self.selection.width > 2 && self.selection.height > 2) {
                self.ui.editing = true;
            }
        }
        self.dirty = true;
    }

    /// 两种渲染后端使用同一尺寸、窗口类型和滚轮层级。
    pub fn selection_label(&self) -> Option<(String, bool)> {
        if self.canvas
            || (self.ui.editing
                && self.nudge_anchor.is_none()
                && !matches!(self.pointer_drag, Some(PointerDrag::Resize { .. })))
        {
            return None;
        }
        let r = self.selection;
        let dims = format!("{} × {}", r.width, r.height);
        if self.pointer_drag.is_some() || self.nudge_anchor.is_some() {
            return Some((dims, false));
        }
        let level = self.hover.level(r);
        if !self.snapped && level.is_none() {
            return Some((dims, false));
        }
        let kind = if r == self.bounds() {
            "全屏"
        } else if self.candidates.iter().any(|c| c.seed && c.rect == r) {
            "窗口"
        } else {
            "区域"
        };
        let text = if let Some((i, n)) = level {
            format!("{dims}  ·  {kind}  {i}/{n}")
        } else {
            format!("{dims}  ·  {kind}")
        };
        Some((text, true))
    }

    fn nudge_key(&mut self, direction: Direction) {
        let op = match (self.ctrl, self.shift) {
            (false, _) => Operation::Move,
            (true, false) => Operation::Expand,
            (true, true) => Operation::Shrink,
        };
        let pixels = if self.shift && !self.ctrl { 10 } else { 1 };
        self.nudge(Nudge {
            op,
            direction,
            pixels,
        });
    }

    pub fn nudge(&mut self, adjustment: Nudge) -> bool {
        if self.exit
            || self.capturing
            || self.selection.width == 0
            || self.selection.height == 0
            || self.pointer_drag.is_some()
            || self.ui.menu.is_some()
            || self.ui.tool != 0
            || self.picked.is_some()
            || self.ui.picker.sampling
            || self.ocr_pending.is_some()
            || self.export_pending.is_some()
            || self.ui.ocr_result.is_some()
            || self.text_editing
            || self.ui.number_input.is_some()
            || self.ui.picker.input.is_some()
        {
            return false;
        }
        if self.canvas {
            if self.preview.is_none()
                || adjustment.op == Operation::Move
                || !matches!(adjustment.direction, Direction::Up | Direction::Down)
            {
                return false;
            }
            let top = adjustment.direction == Direction::Up;
            let rect = adjustment.apply(self.selection, self.bounds());
            self.ui.trim = Some(true);
            self.trim_to(top, if top { rect.y } else { rect.bottom() });
            return true;
        }
        let next = adjustment.apply(self.selection, self.bounds());
        if next == self.selection {
            return true;
        }
        self.dirty = true;
        self.selection = next;
        self.hovered = true;
        self.pending_motion = None;
        self.snapped = false;
        self.hover = Default::default();
        self.nudge_anchor = Some(self.ui.pointer);
        true
    }

    pub fn key(&mut self, key: Keysym, utf8: Option<&str>) {
        if self.export_pending.is_some() {
            return;
        }
        // 确认、保存和微调都以当前显示的选框为准。
        let (ctrl, shift) = (self.ctrl, self.shift);
        self.dirty = true;
        if let Some(panel) = &mut self.ui.ocr_result {
            match key {
                Keysym::Escape => {
                    if !panel.close_lang_menu() {
                        self.clear_ocr();
                    }
                }
                Keysym::a | Keysym::A if ctrl => panel.select_all(),
                Keysym::c | Keysym::C if ctrl => self.copy_reading(),
                Keysym::Page_Up => panel.page(-1),
                Keysym::Page_Down => panel.page(1),
                Keysym::Up => panel.scroll(-1),
                Keysym::Down => panel.scroll(1),
                Keysym::Home => panel.scroll(i32::MIN),
                Keysym::End => panel.scroll(i32::MAX),
                Keysym::s | Keysym::S if ctrl => {
                    self.clear_ocr();
                    let result = self.save();
                    self.report(result);
                }
                _ => {}
            }
            return;
        }
        if self.ui.picker.input.is_some() {
            match key {
                Keysym::Escape => self.ui.picker.input = None,
                Keysym::Return | Keysym::KP_Enter | Keysym::Tab => self.finish_color_input(),
                Keysym::BackSpace => {
                    if let Some((_, s)) = &mut self.ui.picker.input {
                        s.pop();
                    }
                }
                Keysym::c | Keysym::C if ctrl => self.picker_action(Pick::Copy),
                _ => {
                    if !ctrl && let Some(text) = utf8 {
                        self.ui.picker.type_char(text)
                    }
                }
            }
            return;
        }
        if key == Keysym::Escape && self.dismiss_color() {
            return;
        }
        if self.ui.picker.sampling {
            return;
        }
        if self.ui.number_input.is_some() && !ctrl {
            match key {
                Keysym::Escape => self.ui.number_input = None,
                Keysym::Return | Keysym::KP_Enter => self.finish_number_input(),
                Keysym::BackSpace => {
                    if let Some((_, value)) = &mut self.ui.number_input {
                        value.pop();
                    }
                }
                _ => {
                    if let (Some(text), Some((_, value))) = (utf8, &mut self.ui.number_input)
                        && text.chars().all(|ch| ch.is_ascii_digit())
                        && value.len() < 3
                    {
                        value.push_str(text);
                    }
                }
            }
            return;
        }
        if self.text_editing
            && !(ctrl
                && matches!(
                    key,
                    Keysym::z | Keysym::Z | Keysym::y | Keysym::s | Keysym::c
                ))
        {
            match key {
                // Esc 放弃正在输入的文字或还原二次编辑；Ctrl+Enter、切换工具或点击别处提交。
                Keysym::Escape => {
                    self.text_editing = false;
                    self.preedit.clear();
                    self.text_cursor = 0;
                    if let Some((index, before)) = self.editing_mark.take() {
                        self.replace_mark(index, *before);
                        self.pick(Some(index));
                    } else {
                        let bounds = self.pending.take().and_then(|mark| mark.bounds());
                        self.damage(bounds);
                    }
                }
                Keysym::Return | Keysym::KP_Enter if ctrl => self.commit_pending(),
                Keysym::Return | Keysym::KP_Enter => self.insert_text("\n"),
                Keysym::Left => {
                    if let Some(mark) = self.active_text_mark() {
                        let at = Self::clamp_text_cursor(&mark.text, self.text_cursor);
                        self.text_cursor = mark.text[..at]
                            .char_indices()
                            .next_back()
                            .map_or(0, |(i, _)| i);
                    }
                }
                Keysym::Right => {
                    if let Some(mark) = self.active_text_mark() {
                        let at = Self::clamp_text_cursor(&mark.text, self.text_cursor);
                        if let Some(ch) = mark.text[at..].chars().next() {
                            self.text_cursor = at + ch.len_utf8();
                        }
                    }
                }
                Keysym::Home => {
                    if let Some(mark) = self.active_text_mark() {
                        let at = Self::clamp_text_cursor(&mark.text, self.text_cursor);
                        self.text_cursor =
                            mark.text[..at].rfind('\n').map_or(0, |i| i + 1);
                    }
                }
                Keysym::End => {
                    if let Some(mark) = self.active_text_mark() {
                        let at = Self::clamp_text_cursor(&mark.text, self.text_cursor);
                        self.text_cursor = mark.text[at..]
                            .find('\n')
                            .map_or(mark.text.len(), |i| at + i);
                    }
                }
                Keysym::BackSpace => {
                    let cursor = self.text_cursor;
                    let mut next_cursor = cursor;
                    self.refresh_text(|mark| {
                        let at = Self::clamp_text_cursor(&mark.text, cursor);
                        if let Some((prev, _)) = mark.text[..at].char_indices().next_back() {
                            mark.text.replace_range(prev..at, "");
                            next_cursor = prev;
                        } else {
                            next_cursor = at;
                        }
                    });
                    self.text_cursor = next_cursor;
                }
                Keysym::Delete => {
                    let cursor = self.text_cursor;
                    self.refresh_text(|mark| {
                        let at = Self::clamp_text_cursor(&mark.text, cursor);
                        if let Some(ch) = mark.text[at..].chars().next() {
                            mark.text.replace_range(at..at + ch.len_utf8(), "");
                        }
                    });
                }
                _ => {
                    if let Some(text) = utf8
                        && !ctrl
                        && !text.chars().any(char::is_control)
                    {
                        self.insert_text(text);
                    }
                }
            }
            return;
        }
        if self.ui.editing
            && let Some(index) = self.picked
            && !ctrl
            && self.ui.menu.is_none()
            && self.pointer_drag.is_none()
            && matches!(
                key,
                Keysym::Left | Keysym::Right | Keysym::Up | Keysym::Down
            )
        {
            let step = if shift { 10.0 } else { 1.0 };
            let (dx, dy) = match key {
                Keysym::Left => (-step, 0.0),
                Keysym::Right => (step, 0.0),
                Keysym::Up => (0.0, -step),
                Keysym::Down => (0.0, step),
                _ => unreachable!(),
            };
            self.damage_frame();
            self.shift_mark(index, dx, dy);
            self.damage_frame();
            self.edits.push(Edit::Move { index, dx, dy });
            self.redo.clear();
            return;
        }
        match key {
            Keysym::Escape => {
                if self.ui.menu.is_some() {
                    self.ui.menu = None;
                } else if self.pending.is_some() {
                    let bounds = self.pending.take().and_then(|mark| mark.bounds());
                    self.pointer_drag = None;
                    self.damage(bounds);
                } else if self.ui.tool != 0 {
                    self.pick(None);
                    self.ui.tool = 0;
                } else if self.picked.is_some() {
                    self.pick(None);
                } else {
                    self.exit = true;
                }
            }
            Keysym::Left => self.nudge_key(Direction::Left),
            Keysym::Right => self.nudge_key(Direction::Right),
            Keysym::Up => self.nudge_key(Direction::Up),
            Keysym::Down => self.nudge_key(Direction::Down),
            Keysym::z | Keysym::Z if ctrl && shift => self.redo(),
            Keysym::z | Keysym::Z if ctrl => self.undo(),
            Keysym::y | Keysym::Y if ctrl => self.redo(),
            Keysym::s | Keysym::S if ctrl => {
                let result = self.save();
                self.report(result);
            }
            Keysym::c | Keysym::C if ctrl => {
                let result = self.copy();
                self.report(result);
            }
            Keysym::Return | Keysym::KP_Enter if !self.ui.editing => {
                self.nudge_anchor = None;
                self.ui.editing = true;
            }
            Keysym::Return | Keysym::KP_Enter if self.ui.editing => {
                if let Some(index) = self.picked
                    && self
                        .marks
                        .get(index)
                        .is_some_and(|m| m.kind == marks::TEXT && m.movable())
                {
                    self.edit_existing_text(index, None);
                }
            }
            _ => {}
        }
    }
}

pub fn selection_edge(selection: BoxF, position: (f64, f64)) -> u8 {
    let (x, y) = (position.0 as f32, position.1 as f32);
    let (left, top) = (selection.x, selection.y);
    let (right, bottom) = (left + selection.width, top + selection.height);
    if x < left - 8. || x > right + 8. || y < top - 8. || y > bottom + 8. {
        return 0;
    }
    // 窄选区两侧的热区可能重叠，按距离选边，避免总是拖到左上角。
    let nearest = |v: f32, a: f32, b: f32| {
        let (d1, d2) = ((v - a).abs(), (v - b).abs());
        if d1.min(d2) > 8. {
            0
        } else if d1 <= d2 {
            1
        } else {
            2
        }
    };
    match (nearest(x, left, right), nearest(y, top, bottom)) {
        (1, 1) => 5,
        (2, 1) => 6,
        (2, 2) => 7,
        (1, 2) => 8,
        (1, 0) => 1,
        (0, 1) => 2,
        (2, 0) => 3,
        (0, 2) => 4,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::smart_select::{Candidate, Pending};
    use std::sync::mpsc;
    const LEFT: RectPx = RectPx::new(0, 0, 500, 600);
    const RIGHT: RectPx = RectPx::new(500, 0, 500, 600);

    fn setup() -> (
        Core,
        mpsc::Sender<Vec<Candidate>>,
        std::os::unix::net::UnixStream,
    ) {
        let (tx, result) = mpsc::channel();
        let (ready, signal) = std::os::unix::net::UnixStream::pair().unwrap();
        let core = Core::new(CoreInit {
            source: Arc::new(ShmImage::new(1000, 600, 4000).unwrap()),
            physical: (1000, 600),
            logical: (800, 480),
            selection: LEFT,
            direct_edit: false,
            canvas: false,
            save_dir: PathBuf::new(),
            output: None,
            candidates: Some(Pending {
                windows: Vec::new(),
                result,
                ready,
            }),
            settings: Default::default(),
        });
        (core, tx, signal)
    }

    #[test]
    fn picker_drag_and_eyedropper_match_export_after_fractional_scaling() {
        let (mut core, _, _) = setup();
        core.ui.editing = true;
        core.ui.tool = marks::PEN;
        core.ui.set_value(8);
        core.selection = LEFT;
        for px in Arc::get_mut(&mut core.source)
            .unwrap()
            .bytes_mut()
            .chunks_exact_mut(4)
        {
            px.copy_from_slice(&[80, 40, 20, 255]);
        }
        core.set_ui_from_action(Action::Open(Menu::Colors));
        core.set_ui_from_action(Action::Picker(Pick::Input(picker::Field::Hex)));
        core.key(Keysym::a, Some("FF0000"));
        core.key(Keysym::Return, None);
        let m = core
            .ui
            .menu_box(core.logical, core.ui_selection(), Menu::Colors);
        let at = |x: f32, y: f32| (f64::from(m.x + x), f64::from(m.y + y));
        core.handle_press(at(180., 292.));
        core.pointer_motion(at(300., 292.));
        core.handle_release(at(208., 292.));
        assert_eq!(core.ui.color, [255, 0, 0, 128]);
        let start = (30., 90.);
        core.handle_press(start);
        core.handle_release(start);
        assert!(core.marks.is_empty());
        core.set_ui_from_action(Action::Open(Menu::Colors));
        core.handle_press(start);
        core.pointer_motion((115., 90.));
        core.handle_release((150., 90.));
        assert_eq!(core.marks.len(), 1);
        assert_eq!(core.ui.picker.recent, [[255, 0, 0, 255]]);
        let pos = (88., 90.);
        let sampled = core.sample_color(pos).unwrap();
        assert!(sampled[0].abs_diff(138) <= 1 && sampled[1].abs_diff(20) <= 1);
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("paint.png");
        core.export_to(&path).unwrap();
        assert_eq!(ShmImage::read_png(&path).unwrap().rgba(110, 112), sampled);
        core.set_ui_from_action(Action::Picker(Pick::Sample));
        core.handle_press(pos);
        core.handle_release(pos);
        assert_eq!(core.marks.len(), 1);
        assert_eq!(&core.ui.color[..3], &sampled[..3]);
        assert_eq!(core.ui.color[3], 128);
        assert_eq!(core.ui.menu, Some(Menu::Colors));
        core.key(Keysym::Escape, None);
        assert!(!core.exit && core.ui.menu.is_none());
    }

    #[test]
    fn sampling_scrolled_page_and_frozen_backdrop_uses_distinct_origins() {
        let (mut core, _, _) = setup();
        core.selection = RectPx::new(100, 100, 200, 250);
        let bg = Arc::get_mut(&mut core.source).unwrap();
        bg.bytes_mut()[0..4].copy_from_slice(&[44, 33, 22, 255]);
        let mut page = ShmImage::new(200, 1200, 800).unwrap();
        let index = (225 * 200 + 25) * 4;
        page.bytes_mut()[index..index + 4].copy_from_slice(&[6, 23, 72, 255]);
        core.enter_canvas(page);
        assert!(core.scroll_view(160.));
        assert_eq!(core.sample_color((100., 100.)).unwrap(), [72, 23, 6, 255]);
        assert_eq!(core.sample_color((0., 0.)).unwrap(), [22, 33, 44, 255]);
    }

    fn wait_job(core: &mut Core) {
        let mut fd = libc::pollfd {
            fd: core.job_fd().unwrap(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: fd 由 core 持有，poll 期间保持打开。
        assert_eq!(unsafe { libc::poll(&mut fd, 1, 3000) }, 1);
        core.poll_jobs();
        assert!(core.job_fd().is_none());
    }

    #[test]
    fn export_uses_confirmed_snapshot_and_ignores_duplicate_save() {
        let (mut core, _, _) = setup();
        let dir = tempfile::tempdir().unwrap();
        core.save_dir = dir.path().to_owned();
        core.selection = RectPx::new(1, 2, 56, 78);
        core.save().unwrap();
        let fd = core.job_fd().unwrap();
        core.key(Keysym::Escape, None);
        core.save().unwrap();
        assert_eq!(core.job_fd(), Some(fd));
        assert!(!core.exit);
        core.selection = RIGHT;
        wait_job(&mut core);
        assert!(core.exit);
        let files: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(files.len(), 1);
        let image = ShmImage::read_png(&files[0].as_ref().unwrap().path()).unwrap();
        assert_eq!((image.width(), image.height()), (56, 78));
    }

    #[test]
    fn failed_export_keeps_editor_open_for_retry() {
        let (mut core, _, _) = setup();
        let dir = tempfile::tempdir().unwrap();
        core.save_dir = dir.path().join("file");
        std::fs::write(&core.save_dir, "not a directory").unwrap();
        core.save().unwrap();
        wait_job(&mut core);
        assert!(!core.exit && core.ui.error.is_some());
        core.save_dir = dir.path().to_owned();
        core.save().unwrap();
        wait_job(&mut core);
        assert!(core.exit && core.ui.error.is_none());
    }

    #[test]
    fn ocr_worker_encodes_selection_and_wakes_editor() {
        let (mut core, _, _) = setup();
        core.ocr_config.command = Some(config::OcrCommand::Shell(
            r#"test -s "$BABRY_OCR_IMAGE" && test "$BABRY_OCR_WIDTH" = 500 || exit 1"#.into(),
        ));
        core.start_ocr();
        assert!(core.ui.ocr_busy);
        wait_job(&mut core);
        assert!(!core.ui.ocr_busy && !core.exit);
        assert!(core.ui.error.is_none(), "{:?}", core.ui.error);
        assert!(core.ui.active_banner().unwrap().0.contains("未识别"));
    }

    #[test]
    fn canvas_keeps_history_in_local_coordinates() {
        let (mut core, _, _) = setup();
        core.selection = RectPx::new(300, 200, 220, 240);
        for x in [340., 360.] {
            core.pending = Some(Mark::new(marks::PEN, x, 240., [255, 0, 0, 255], 4));
            core.commit_pending();
        }
        core.undo();
        core.enter_canvas(ShmImage::new(220, 1600, 880).unwrap());
        core.redo();
        assert_eq!(core.marks[0].points[0], (40., 40.));
        assert_eq!(core.marks[1].points[0], (60., 40.));
        core.dirty = false;
        core.pointer_motion((311., 120.));
        assert!(!core.dirty);
    }

    fn windows() -> Vec<Candidate> {
        [LEFT, RIGHT]
            .map(|rect| Candidate {
                rect,
                quality: 1.0,
                seed: true,
                primary: rect == LEFT,
                layer: 0,
            })
            .to_vec()
    }

    #[test]
    fn live_handles_pin_rows_without_changing_the_capture_region() {
        let (mut core, _, _) = setup();
        core.ui.editing = true;
        core.begin_capture(String::new());
        let image = |h| ShmImage::new(500, h, 2000).unwrap();
        let update = |core: &mut Core, h| {
            core.preview = crate::stitch::Preview::from_image(&image(h));
        };
        let crop = |c: &Core| c.preview_crop(c.preview.as_ref().unwrap());
        let point = |c: &Core, row| {
            let layout = c.overview().unwrap();
            (
                f64::from(layout.panel.x + layout.panel.width / 2.),
                f64::from(layout.y(row, c.preview.as_ref().unwrap().height)),
            )
        };
        let drag = |c: &mut Core, start, end, cursor| {
            let from = point(c, start);
            let to = point(c, end);
            assert_eq!(c.cursor_for(from), cursor);
            c.handle_press(from);
            c.pointer_motion(to);
            c.handle_release(to);
            assert_eq!(c.selection, LEFT);
            assert_eq!(c.view, (0, 0));
        };
        update(&mut core, 1200);
        drag(&mut core, 0, 250, Cursor::Resize(2));
        update(&mut core, 2400);
        assert_eq!(crop(&core), RectPx::new(0, 250, 500, 2150));
        drag(&mut core, 2400, 1800, Cursor::Resize(4));
        update(&mut core, 3200);
        assert_eq!(crop(&core), RectPx::new(0, 250, 500, 1550));
        let button = core.overview().unwrap().follow();
        let click = |c: &mut Core, b: BoxF| {
            let p = (f64::from(b.x + 12.), f64::from(b.y + 12.));
            c.handle_press(p);
            c.handle_release(p);
        };
        click(&mut core, button);
        update(&mut core, 3600);
        assert_eq!(crop(&core), RectPx::new(0, 250, 500, 3350));
        drag(&mut core, 3600, 3100, Cursor::Resize(4));
        drag(&mut core, 3100, 3600, Cursor::Resize(4));
        update(&mut core, 3900);
        assert_eq!(crop(&core).bottom(), 3900);
        let reset = core.overview().unwrap().reset;
        click(&mut core, reset);
        assert_eq!(crop(&core), RectPx::new(0, 0, 500, 3900));

        drag(&mut core, 0, 900, Cursor::Resize(2));
        drag(&mut core, 3900, 2450, Cursor::Resize(4));
        core.end_capture();
        core.enter_canvas(image(4050));
        assert_eq!(core.window, LEFT);
        assert_eq!(core.selection, RectPx::new(0, 900, 500, 1550));
        assert_eq!(core.visible().y, 900);
        assert_eq!(core.snapshot().source.height(), 4050);
        let reset = core.overview().unwrap().reset;
        click(&mut core, reset);
        assert_eq!(core.selection, core.bounds());
    }

    #[test]
    fn live_trim_resolves_the_last_frame_and_clears_after_failure() {
        let (mut core, _, _) = setup();
        core.ui.editing = true;
        let image = |h| ShmImage::new(500, h, 2000).unwrap();
        core.begin_capture(String::new());
        core.preview = crate::stitch::Preview::from_image(&image(1200));
        core.trim_to(false, 700);
        core.trim_to(true, 1500);
        let crop = core.preview_crop(core.preview.as_ref().unwrap());
        assert_eq!(crop, RectPx::new(0, 699, 500, 1));
        let layout = core.overview().unwrap();
        let y = f64::from(layout.y(crop.y, 1200));
        let x = f64::from(layout.panel.x + layout.panel.width / 2.);
        assert_eq!(core.cursor_for((x - 16., y)), Cursor::Resize(2));
        assert_eq!(core.cursor_for((x + 16., y)), Cursor::Resize(4));
        core.handle_press((x - 16., y));
        core.end_capture();
        assert!(core.pointer_drag.is_none());
        assert!(core.overview().is_none());
        assert_eq!(core.selection, LEFT);
        core.begin_capture(String::new());
        core.preview = crate::stitch::Preview::from_image(&image(1500));
        core.trim_to(true, 180);
        core.end_capture();
        core.enter_canvas(image(1650));
        assert_eq!(core.selection, RectPx::new(0, 180, 500, 1470));
    }

    #[test]
    fn longshot_handles_trim_the_export_without_destroying_pixels() {
        let (mut core, _, _) = setup();
        let mut page = ShmImage::new(500, 2400, 2000).unwrap();
        for (y, row) in page.bytes_mut().chunks_exact_mut(2000).enumerate() {
            row[..4].copy_from_slice(&[0, 0, y as u8, 255]);
        }
        core.enter_canvas(page);
        let layout = core.overview().unwrap();
        let x = f64::from(layout.image.x + layout.image.width / 2.);
        let point = |f: f64| {
            (
                x,
                f64::from(layout.image.y) + f * f64::from(layout.image.height),
            )
        };
        core.handle_press(point(1.));
        core.pointer_motion(point(0.75));
        core.handle_release(point(0.75));
        assert_eq!(core.selection, RectPx::new(0, 0, 500, 1800));
        core.handle_press(point(0.));
        core.handle_release(point(0.25));
        assert_eq!(core.selection, RectPx::new(0, 600, 500, 1200));
        assert!(core.nudge(Nudge {
            op: Operation::Shrink,
            direction: Direction::Down,
            pixels: 7
        }));
        let snapshot = core.snapshot();
        assert_eq!(snapshot.selection, RectPx::new(0, 600, 500, 1193));
        assert_eq!(snapshot.source.height(), 2400);
        let mut bytes = Vec::new();
        export::encode_png(
            &mut bytes,
            &snapshot.source,
            snapshot.selection,
            &[],
            &mut core.fonts,
        )
        .unwrap();
        let png = ShmImage::read_png_bytes(&bytes).unwrap();
        assert_eq!((png.width(), png.height()), (500, 1193));
        assert_eq!(png.rgba(0, 0)[0], 600u32 as u8);
        assert_eq!(png.rgba(0, 1192)[0], 1792u32 as u8);
        let reset = (layout.reset.x as f64 + 10., layout.reset.y as f64 + 10.);
        core.handle_press(reset);
        core.handle_release(reset);
        assert_eq!(core.selection, core.bounds());
        core.set_ui_from_action(Action::Longshot);
        assert!(core.overview().is_none());
        core.set_ui_from_action(Action::Longshot);
        assert!(core.overview().is_some());
    }

    #[test]
    fn label_follows_the_same_levels_as_the_wheel() {
        let (mut core, tx, _signal) = setup();
        let mut items = windows();
        items.push(Candidate {
            rect: RectPx::new(70, 70, 160, 90),
            seed: false,
            primary: false,
            quality: 0.95,
            layer: 0,
        });
        tx.send(items).unwrap();
        core.poll_candidates();
        let p = (100., 100.);
        core.pointer_motion(p);
        for (step, expected) in [
            (0, "区域  1/3"),
            (-1, "窗口  2/3"),
            (-1, "全屏  3/3"),
            (1, "窗口  2/3"),
            (1, "区域  1/3"),
        ] {
            if step != 0 {
                core.axis(p, step, 15. * step as f64);
            }
            let (text, snap) = core.selection_label().unwrap();
            assert!(snap && text.ends_with(expected), "{text} != {expected}");
        }
        core.key(Keysym::Return, None);
        assert!(core.selection_label().is_none());
    }

    #[test]
    fn arrows_adjust_physical_pixels_and_survive_late_detection() {
        let (mut core, tx, _signal) = setup();
        core.pointer_enter((100., 100.));
        core.selection = RectPx::new(32, 30, 120, 60);
        core.key(Keysym::Left, None);
        core.shift = true;
        core.key(Keysym::Down, None);
        tx.send(windows()).unwrap();
        core.poll_candidates();
        core.pointer_motion((101., 101.));
        assert_eq!(core.selection, RectPx::new(31, 40, 120, 60));
        assert_eq!(
            core.selection_label(),
            Some(("120 × 60".to_string(), false))
        );
        core.ctrl = true;
        core.key(Keysym::Up, None);
        core.shift = false;
        core.key(Keysym::Right, None);
        assert_eq!(core.selection, RectPx::new(31, 41, 121, 59));
        core.key(Keysym::Return, None);
        assert!(core.selection_label().is_none());
        core.key(Keysym::Left, None);
        assert_eq!(core.selection, RectPx::new(30, 41, 122, 59));
        assert!(core.selection_label().is_some());
        core.pointer_motion((120., 120.));
        assert!(core.selection_label().is_none());
    }

    #[test]
    fn adjustment_stays_in_bounds_and_respects_active_tools() {
        let (mut core, _, _) = setup();
        core.ui.editing = true;
        core.ctrl = true;
        core.selection = core.bounds();
        for key in [Keysym::Left, Keysym::Right, Keysym::Up, Keysym::Down] {
            core.key(key, None);
        }
        assert_eq!(core.selection, core.bounds());
        let pixel = RectPx::new(999, 599, 1, 1);
        core.selection = pixel;
        core.shift = true;
        for key in [Keysym::Left, Keysym::Right, Keysym::Up, Keysym::Down] {
            core.key(key, None);
        }
        assert_eq!(core.selection, pixel);
        core.ctrl = false;
        core.ui.tool = marks::PEN;
        core.key(Keysym::Left, None);
        core.ui.tool = 0;
        core.canvas = true;
        core.key(Keysym::Up, None);
        assert_eq!(core.selection, pixel);
    }

    #[test]
    fn click_confirms_a_single_pixel_after_keyboard_adjustment() {
        let (mut core, _, _) = setup();
        core.selection = RectPx::new(10, 10, 2, 1);
        core.ctrl = true;
        core.shift = true;
        core.key(Keysym::Right, None);
        core.handle_press((8., 8.));
        core.handle_release((8., 8.));
        assert!(core.ui.editing);
        assert_eq!(core.selection, RectPx::new(10, 10, 1, 1));
    }

    #[test]
    fn thin_selection_uses_nearest_corner_and_clamps_at_final_pixel() {
        let (mut core, _, _) = setup();
        core.ui.editing = true;
        core.selection = RectPx::new(990, 590, 10, 10);
        let s = core.ui_selection();
        assert_eq!(selection_edge(s, (799., 479.)), 7);
        assert_eq!(selection_edge(s, (792., 472.)), 5);
        core.pointer_drag = Some(PointerDrag::Resize {
            start: (792., 472.),
            origin: core.selection,
            edge: 5,
        });
        core.update_pointer_drag((800., 480.));
        assert_eq!(core.selection, RectPx::new(999, 599, 1, 1));
        assert_eq!(core.selection_label(), Some(("1 × 1".to_owned(), false)));
    }

    #[test]
    fn last_motion_before_completion_is_applied_without_another_motion() {
        let (mut core, tx, _signal) = setup();
        core.pointer_enter((100., 100.));
        core.pointer_motion((200., 100.));
        core.pointer_motion((560., 240.));
        core.dirty = false;
        tx.send(windows()).unwrap();
        core.poll_candidates();
        assert!(core.dirty);
        assert_eq!(core.selection, RIGHT);
        core.handle_press((560., 240.));
        core.handle_release((560., 240.));
        assert!(core.ui.editing);
        assert_eq!(core.selection, RIGHT);
    }

    #[test]
    fn provisional_window_is_refined_only_until_confirmed() {
        for confirmed in [true, false] {
            let (mut core, tx, _signal) = setup();
            core.candidates = windows();
            let point = (560., 240.);
            core.pointer_motion(point);
            assert_eq!(core.selection, RIGHT);
            if confirmed {
                core.handle_press(point);
                core.handle_release(point);
            }
            let mut result = windows();
            let control = RectPx::new(680, 280, 40, 40);
            result.push(Candidate {
                rect: control,
                quality: 1.,
                seed: false,
                primary: false,
                layer: 0,
            });
            tx.send(result).unwrap();
            core.poll_candidates();
            assert_eq!(core.selection, if confirmed { RIGHT } else { control });
        }
    }

    #[test]
    fn click_confirms_the_displayed_window_even_if_cv_just_finished() {
        let (mut core, tx, _signal) = setup();
        core.candidates = windows();
        let point = (560., 240.);
        core.pointer_motion(point);
        let mut result = windows();
        result.push(Candidate {
            rect: RectPx::new(680, 280, 40, 40),
            quality: 1.,
            seed: false,
            primary: false,
            layer: 0,
        });
        tx.send(result).unwrap();
        core.handle_press(point);
        core.poll_candidates();
        core.handle_release(point);
        assert!(core.ui.editing);
        assert_eq!(core.selection, RIGHT);
    }

    #[test]
    fn wheel_before_first_motion_wins_over_pending_default() {
        let (mut core, tx, _signal) = setup();
        core.candidates = windows();
        core.axis((100., 100.), -1, -15.);
        assert_eq!(core.selection, core.bounds());
        tx.send(windows()).unwrap();
        core.poll_candidates();
        assert_eq!(core.selection, core.bounds());
    }

    #[test]
    fn enter_keeps_focus_and_late_candidates_respect_drag() {
        let (mut core, tx, _signal) = setup();
        core.pointer_enter((560., 240.));
        tx.send(windows()).unwrap();
        core.poll_candidates();
        assert_eq!(core.selection, LEFT);
        let (mut core, tx, _signal) = setup();
        core.pointer_motion((560., 240.));
        core.handle_press((560., 240.));
        core.pointer_motion((640., 320.));
        tx.send(windows()).unwrap();
        core.poll_candidates();
        assert_eq!(core.selection, RectPx::new(700, 300, 100, 100));
    }

    #[test]
    fn ready_signal_follows_result_even_if_poll_starts_late() {
        use std::io::Read;
        let mut pending = Pending::spawn(Vec::new(), |_| windows()).unwrap();
        pending
            .ready
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        assert_eq!(pending.ready.read(&mut [0]).unwrap(), 0);
        assert_eq!(pending.result.try_recv().unwrap(), windows());
    }

    #[test]
    fn shape_tool_drags_border_auto_picks_and_draws_inside_hollow_area() {
        let (mut core, _, _) = setup();
        core.ui.editing = true;
        core.selection = core.bounds();
        core.ui.tool = marks::RECTANGLE;

        // 画一个矩形，松手后自动选中（无需按 Esc）。
        core.handle_press((80., 80.));
        core.pointer_motion((240., 200.));
        core.handle_release((240., 200.));
        assert_eq!(core.marks.len(), 1);
        assert_eq!(core.picked, Some(0));
        assert!(core.frame_mark().is_some());

        // 直接拖动已有矩形的边框移动位置。
        let before = core.marks[0].geometry();
        core.handle_press((80., 140.));
        core.pointer_motion((100., 156.));
        core.handle_release((100., 156.));
        let after = core.marks[0].geometry();
        assert!((after.0 - before.0 - 25.0).abs() < 1.0);
        assert!((after.1 - before.1 - 20.0).abs() < 1.0);
        assert_eq!(core.marks.len(), 1);

        // 在矩形空心内部继续画第二个矩形。
        core.handle_press((160., 140.));
        core.pointer_motion((200., 170.));
        core.handle_release((200., 170.));
        assert_eq!(core.marks.len(), 2);
        assert_eq!(core.picked, Some(1));

        // 按一次 Esc 退回无工具并取消选中。
        core.key(Keysym::Escape, None);
        assert_eq!(core.ui.tool, 0);
        assert_eq!(core.picked, None);
    }

    #[test]
    fn text_reedit_cursor_drag_escape_undo_and_preedit() {
        let (mut core, _, _) = setup();
        core.ui.editing = true;
        core.selection = core.bounds();
        core.ui.tool = marks::TEXT;
        core.ui.color = [255, 0, 0, 255];

        // 新建文字并输入。
        core.handle_press((100., 100.));
        assert!(core.text_editing);
        core.insert_text("abcd");
        assert_eq!(core.text_cursor, 4);
        core.commit_pending();
        assert_eq!(core.marks.len(), 1);
        assert_eq!(core.picked, Some(0));

        // 文字工具下单击已有文字进入二次编辑。
        let text_center = {
            let (l, t, r, b) = core.marks[0].geometry();
            let s = f64::from(core.scale());
            (f64::from((l + r) * 0.5) / s, f64::from((t + b) * 0.5) / s)
        };
        core.handle_press(text_center);
        core.handle_release(text_center);
        assert!(core.text_editing);
        assert_eq!(core.editing_mark.as_ref().map(|(i, _)| *i), Some(0));

        // 方向键/Home/End/BackSpace/Delete/中间插入。
        core.key(Keysym::End, None);
        core.key(Keysym::Left, None);
        core.key(Keysym::Left, None);
        core.insert_text("XY");
        assert_eq!(core.marks[0].text, "abXYcd");
        core.key(Keysym::BackSpace, None);
        assert_eq!(core.marks[0].text, "abXcd");
        core.key(Keysym::Delete, None);
        assert_eq!(core.marks[0].text, "abXd");

        // 预编辑文字临时插入光标处并正确还原。
        core.preedit = "拼".into();
        let caret = core.caret_rect();
        assert!(caret.is_some());
        let span = core.insert_preedit_for_draw();
        assert_eq!(core.marks[0].text, "abX拼d");
        core.remove_preedit_after_draw(span);
        assert_eq!(core.marks[0].text, "abXd");
        core.preedit.clear();

        // 按 Esc 放弃二次编辑并完整还原。
        core.key(Keysym::Escape, None);
        assert!(!core.text_editing);
        assert_eq!(core.marks[0].text, "abcd");
        assert_eq!(core.picked, Some(0));

        // 切到无工具后双击已有文字进入二次编辑，修改样式并提交。
        core.ui.tool = 0;
        core.handle_press(text_center);
        core.handle_release(text_center);
        core.handle_press(text_center);
        core.handle_release(text_center);
        assert!(core.text_editing);
        core.key(Keysym::End, None);
        core.insert_text("!");
        core.ui.color = [0, 0, 255, 255];
        core.apply_text_style();
        core.commit_pending();
        assert_eq!(core.marks[0].text, "abcd!");
        assert_eq!(core.marks[0].color, [0, 0, 255, 255]);

        // 撤销和重做。
        core.undo();
        assert_eq!(core.marks[0].text, "abcd");
        assert_eq!(core.marks[0].color, [255, 0, 0, 255]);
        core.redo();
        assert_eq!(core.marks[0].text, "abcd!");

        // 选中状态下方向键微调位置并支持撤销。
        let x0 = core.marks[0].x1;
        core.key(Keysym::Right, None);
        core.shift = true;
        core.key(Keysym::Down, None);
        core.shift = false;
        assert!((core.marks[0].x1 - (x0 + 1.0)).abs() < 0.01);
        core.undo();
        assert!((core.marks[0].x1 - (x0 + 1.0)).abs() < 0.01);
        core.undo();
        assert!((core.marks[0].x1 - x0).abs() < 0.01);

        // 清空文字后提交不可再命中，撤销可恢复。
        core.edit_existing_text(0, None);
        core.key(Keysym::Home, None);
        for _ in 0..5 {
            core.key(Keysym::Delete, None);
        }
        core.commit_pending();
        assert!(!core.marks[0].movable());
        core.undo();
        assert!(core.marks[0].movable());
        assert_eq!(core.marks[0].text, "abcd!");
    }

    #[test]
    fn translate_requires_ocr_to_be_available() {
        let (mut core, _, _) = setup();
        core.ocr_config = OcrConfig::default();
        core.translate_config = TranslateConfig {
            enabled: Some(true),
            command: Some(crate::config::OcrCommand::Shell("cat".into())),
            ..TranslateConfig::default()
        };
        assert!(core.translate_config.is_available());
        assert!(!core.ocr_config.is_available());
        assert!(!core.translate_available());

        core.ocr_config.enabled = Some(true);
        core.ocr_config.command = Some(crate::config::OcrCommand::Shell("cat".into()));
        assert!(core.translate_available());
    }
}
