//! 编辑器的 Wayland 合成层。
//!
//! 截图本身是主表面的 wl_shm 缓冲区，只提交一次；遮罩、边框、手柄、工具栏、
//! 菜单和标注瓦片都是 wl_subsurface。选区变化只改变子表面的位置和视口尺寸，
//! 不重绘整帧，合成器也不必重新上传整张截图。
use crate::editor::NativeEditor;
use babry::{
    core::RectPx,
    font::Fonts,
    marks::{self, Mark},
    native_ui::{self, Backdrop, BoxF, EditorUi, NoticeKind},
    shm_image::{self, ShmImage},
};
use smithay_client_toolkit::{
    compositor::{CompositorState, Region},
    reexports::{
        client::{
            Connection, QueueHandle,
            protocol::{
                wl_buffer::WlBuffer, wl_display::WlDisplay, wl_shm, wl_shm_pool::WlShmPool,
                wl_subsurface::WlSubsurface, wl_surface::WlSurface,
            },
        },
        protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
    },
    shm::{
        Shm,
        raw::RawPool,
        slot::{Buffer, SlotPool},
    },
    subcompositor::SubcompositorState,
};
use std::{
    os::fd::AsFd,
    time::{Duration, Instant},
};
use tiny_skia::PixmapMut;

/// 逻辑坐标矩形 (x, y, width, height)。
pub type IRect = (i32, i32, i32, i32);

/// 标注瓦片缓冲区的 wl_buffer 用户数据：全局槽位编号。
#[derive(Clone, Copy, Debug)]
pub struct TileSlot(pub usize);

/// 旧 wl_buffer 已销毁且合成器处理完该请求后，才能给底层 memfd 打洞。
#[derive(Clone, Copy, Debug)]
pub struct RetiredSlot(pub usize);

pub struct Plane {
    pub surface: WlSurface,
    subsurface: WlSubsurface,
    viewport: WpViewport,
    shown: bool,
    geometry: IRect,
}

impl Plane {
    fn new(
        compositor: &CompositorState,
        subcompositor: &SubcompositorState,
        viewporter: &WpViewporter,
        parent: &WlSurface,
        qh: &QueueHandle<NativeEditor>,
    ) -> Result<Self, String> {
        let (subsurface, surface) = subcompositor.create_subsurface(parent.clone(), qh);
        // 空输入区域：所有指针事件都落到主表面，坐标系保持唯一。
        let region = Region::new(compositor).map_err(|error| error.to_string())?;
        surface.set_input_region(Some(region.wl_region()));
        let viewport = viewporter.get_viewport(&surface, qh, ());
        Ok(Self {
            surface,
            subsurface,
            viewport,
            shown: false,
            geometry: (i32::MIN, i32::MIN, 0, 0),
        })
    }

    /// 用 1×1 纯色缓冲区覆盖一个逻辑矩形。返回是否产生了需要父表面提交的变化。
    fn show_solid(&mut self, buffer: &WlBuffer, rect: IRect) -> bool {
        if rect.2 <= 0 || rect.3 <= 0 {
            return self.hide();
        }
        let mut commit = false;
        if !self.shown {
            self.surface.attach(Some(buffer), 0, 0);
            self.surface.damage_buffer(0, 0, 1, 1);
            self.shown = true;
            commit = true;
        }
        let moved = self.move_to(rect.0, rect.1);
        if (rect.2, rect.3) != (self.geometry.2, self.geometry.3) {
            self.viewport.set_destination(rect.2, rect.3);
            self.geometry.2 = rect.2;
            self.geometry.3 = rect.3;
            commit = true;
        }
        if commit {
            self.surface.commit();
        }
        commit || moved
    }

    fn move_to(&mut self, x: i32, y: i32) -> bool {
        if (x, y) == (self.geometry.0, self.geometry.1) {
            return false;
        }
        self.subsurface.set_position(x, y);
        self.geometry.0 = x;
        self.geometry.1 = y;
        true
    }

    fn destroy(self) {
        self.viewport.destroy();
        self.subsurface.destroy();
        self.surface.destroy();
    }

    fn hide(&mut self) -> bool {
        if !self.shown {
            return false;
        }
        self.surface.attach(None, 0, 0);
        self.surface.commit();
        self.shown = false;
        // 重现时同时提交位置和视口，避免只恢复内容而漏掉父表面的双缓冲位置状态。
        self.geometry = (i32::MIN, i32::MIN, 0, 0);
        true
    }
}

/// 带双缓冲内容的小平面（工具栏、菜单、标签、错误提示）。
struct Panel {
    plane: Plane,
    buffers: Vec<Buffer>,
    size: (u32, u32),
}

impl Panel {
    fn render(
        &mut self,
        pool: &mut SlotPool,
        rect: IRect,
        physical: (u32, u32),
        draw: impl FnOnce(&mut [u8], (u32, u32)) -> Result<(), String>,
    ) -> Result<bool, String> {
        if self.size != physical {
            self.buffers.clear();
            self.size = physical;
        }
        let index = match self.buffers.iter().position(|b| b.canvas(pool).is_some()) {
            Some(index) => index,
            None if self.buffers.len() < 2 => {
                let (buffer, _) = pool
                    .create_buffer(
                        physical.0 as i32,
                        physical.1 as i32,
                        physical.0 as i32 * 4,
                        wl_shm::Format::Argb8888,
                    )
                    .map_err(|error| format!("无法创建界面缓冲区: {error}"))?;
                self.buffers.push(buffer);
                self.buffers.len() - 1
            }
            // 两个缓冲区都仍由合成器持有：保留脏状态，release 后再画。
            None => return Ok(false),
        };
        let canvas = self.buffers[index]
            .canvas(pool)
            .ok_or("界面缓冲区仍在使用")?;
        canvas.fill(0);
        draw(canvas, physical)?;
        rgba_to_bgra(canvas);
        self.buffers[index]
            .attach_to(&self.plane.surface)
            .map_err(|error| format!("附加界面缓冲区失败: {error:?}"))?;
        self.plane
            .surface
            .damage_buffer(0, 0, physical.0 as i32, physical.1 as i32);
        self.plane.viewport.set_destination(rect.2, rect.3);
        self.plane.geometry.2 = rect.2;
        self.plane.geometry.3 = rect.3;
        self.plane.move_to(rect.0, rect.1);
        self.plane.surface.commit();
        self.plane.shown = true;
        Ok(true)
    }

    fn hide(&mut self) -> bool {
        self.plane.hide()
    }
}

/// tiny-skia 输出预乘 RGBA；wl_shm Argb8888 的内存顺序为 BGRA。
fn rgba_to_bgra(bytes: &mut [u8]) {
    for pixel in bytes.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
}

struct SlotState {
    buffer: Option<WlBuffer>,
    busy: bool,
    resident: bool,
    retiring: bool,
}

struct Tile {
    plane: Plane,
    attached: Option<usize>,
}

/// 标注瓦片：每个瓦片固定两个槽位，整池按需分配物理页。
struct Tiles {
    pool: RawPool,
    display: WlDisplay,
    logical: u32,
    cols: u32,
    rows: u32,
    slot_bytes: usize,
    tiles: Vec<Option<Tile>>,
    slots: Vec<SlotState>,
    pending: std::collections::BTreeSet<usize>,
    preview: bool,
}

impl Tiles {
    fn new(
        shm: &Shm,
        display: WlDisplay,
        logical: (u32, u32),
        scale: f32,
        step: u32,
    ) -> Result<Self, String> {
        // 瓦片约 256 物理像素见方，逻辑边长对齐到缩放网格，保证瓦片边缘落在整数物理像素。
        let size = (((256.0 / scale) / step as f32).ceil() as u32).max(1) * step;
        // 为分数视口的双线性采样保留四周各 1 像素，另留取整误差。
        let max_physical = (size as f32 * scale).ceil() as u32 + 4;
        let cols = logical.0.div_ceil(size);
        let rows = logical.1.div_ceil(size);
        let slot_bytes = (max_physical as usize * max_physical as usize * 4).next_multiple_of(4096);
        let count = (cols * rows) as usize;
        let len = slot_bytes * count * 2;
        if len > i32::MAX as usize {
            return Err("标注瓦片池超过 wl_shm 上限".into());
        }
        // memfd 是稀疏文件：未绘制的瓦片不占物理内存。
        let pool = RawPool::new(len.max(4096), shm)
            .map_err(|error| format!("无法创建标注共享内存: {error}"))?;
        Ok(Self {
            pool,
            display,
            logical: size,
            cols,
            rows,
            slot_bytes,
            tiles: (0..count).map(|_| None).collect(),
            slots: (0..count * 2)
                .map(|_| SlotState {
                    buffer: None,
                    busy: false,
                    resident: false,
                    retiring: false,
                })
                .collect(),
            pending: Default::default(),
            preview: false,
        })
    }

    fn release_slot(&mut self, slot: usize, qh: &QueueHandle<NativeEditor>) {
        let state = &mut self.slots[slot];
        if state.busy || state.retiring || !state.resident {
            return;
        }
        if let Some(buffer) = state.buffer.take() {
            // KWin 的 udmabuf 导入会固定 memfd 的物理页。wl_buffer.release 只代表
            // 允许 CPU 写入，不代表导入对象已销毁；打洞后继续复用同一个 wl_buffer
            // 会让 GPU 读到旧页。先销毁 buffer，再用 sync 确认服务端处理完销毁请求。
            buffer.destroy();
            state.retiring = true;
            self.display.sync(qh, RetiredSlot(slot));
        } else {
            // 新绘制但完全透明的槽位尚未创建 wl_buffer，无服务端导入，直接归还。
            self.reclaim(slot);
        }
    }

    fn reclaim(&mut self, slot: usize) {
        let state = &mut self.slots[slot];
        debug_assert!(!state.busy && state.buffer.is_none());
        let offset = slot * self.slot_bytes;
        shm_image::release_pages(self.pool.as_fd(), offset, self.slot_bytes);
        state.resident = false;
        state.retiring = false;
    }

    fn released(&mut self, slot: usize, qh: &QueueHandle<NativeEditor>) {
        let Some(state) = self.slots.get_mut(slot) else {
            return;
        };
        state.busy = false;
        let attached = self.tiles[slot / 2].as_ref().and_then(|tile| tile.attached);
        // 连续预览期间保留双缓冲，包括暂时隐藏、随后可能重现的图形瓦片。
        // 笔画提交后只保留当前画面，隐藏瓦片归还两个槽位。
        if attached != Some(slot) && !self.preview {
            self.release_slot(slot, qh);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct ToolbarKey {
    tool: u8,
    shape: u8,
    effect: u8,
    color: [u8; 4],
    value: u32,
    min: u32,
    max: u32,
    strength: u32,
    next_number: u32,
    ocr_enabled: bool,
    ocr_busy: bool,
    longshot: bool,
    dark: bool,
    colors_open: bool,
    hovered: Option<native_ui::Action>,
    pressed: Option<native_ui::Action>,
    number_input: Option<(bool, String)>,
    rect: IRect,
    backdrop_sel: Option<RectPx>,
}

/// 选区边界始终对应导出矩形，只有手柄和标签做短暂的缓动。
#[derive(Default)]
struct SnapMotion {
    last: Option<RectPx>,
    started: Option<Instant>,
}

impl SnapMotion {
    fn update(&mut self, selection: RectPx, snapped: bool, now: Instant) -> f32 {
        let previous = self.last.replace(selection);
        if !snapped {
            self.started = None;
        } else if previous.is_some_and(|r| {
            // 后台把初始窗口校正一两个像素时，不要让角点无故跳动。
            r.x.abs_diff(selection.x) > 2
                || r.y.abs_diff(selection.y) > 2
                || r.right().abs_diff(selection.right()) > 2
                || r.bottom().abs_diff(selection.bottom()) > 2
        }) {
            self.started = Some(now);
        }
        let Some(start) = self.started else {
            return 0.;
        };
        let duration = Duration::from_millis(110);
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= duration {
            self.started = None;
            return 0.;
        }
        let t = elapsed.as_secs_f32() / duration.as_secs_f32();
        (1. - t) * (1. - t)
    }
}

pub struct Scene {
    pub logical: (u32, u32),
    pub physical: (u32, u32),
    scale: f32,
    step: i32,
    compositor: CompositorState,
    subcompositor: SubcompositorState,
    viewporter: WpViewporter,
    parent: WlSurface,
    _screenshot_pool: WlShmPool,
    _screenshot: WlBuffer,
    _solid_pool: RawPool,
    mask_buffer: WlBuffer,
    border_buffer: WlBuffer,
    caret_buffer: WlBuffer,
    panel_pool: SlotPool,
    handle_sprites: Vec<(Buffer, (i32, i32))>,
    masks: Vec<Plane>,
    borders: Vec<Plane>,
    handles: Vec<Plane>,
    label: Panel,
    snap_motion: SnapMotion,
    toolbar: Panel,
    menu: Panel,
    tooltip: Panel,
    caret: Plane,
    error: Panel,
    tiles: Tiles,
    preview_cache: marks::PreviewCache,
    label_key: Option<(String, bool, bool, IRect, Option<RectPx>)>,
    toolbar_key: Option<ToolbarKey>,
    menu_key: Option<(ToolbarKey, native_ui::Menu, native_ui::Picker)>,
    tooltip_key: Option<(native_ui::Popup, bool, IRect, Option<RectPx>)>,
    error_key: Option<(String, NoticeKind, bool, IRect, Option<RectPx>)>,
}

pub struct SceneInput<'a> {
    pub selection: RectPx,
    pub label: Option<(String, bool)>,
    pub ui: &'a EditorUi,
    pub marks: &'a [Mark],
    pub committed: usize,
    pub history_epoch: u64,
    pub source: &'a ShmImage,
    pub fonts: &'a mut Fonts,
    pub preview: bool,
    /// 文字光标的物理坐标矩形。
    pub caret: Option<RectPx>,
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

#[derive(Debug)]
struct TileGeometry {
    logical: IRect,
    pixels: RectPx,
    source: (f64, f64, f64, f64),
}

/// wp_viewport 的 source 使用 wl_fixed（1/256 像素）。相邻瓦片共用同一个
/// 量化后的边界，并保留外侧采样像素，防止 1.2 等缩放下接缝或整体累计偏移。
fn tile_geometry(
    logical: (u32, u32),
    physical: (u32, u32),
    size: u32,
    index: usize,
) -> TileGeometry {
    let cols = logical.0.div_ceil(size);
    let (col, row) = (index as u32 % cols, index as u32 / cols);
    let (x0, y0) = (col * size, row * size);
    let (x1, y1) = (
        ((col + 1) * size).min(logical.0),
        ((row + 1) * size).min(logical.1),
    );
    let fixed = |value: u32, full: u32, logical: u32| {
        (value as f64 * full as f64 / logical as f64 * 256.0).round() / 256.0
    };
    let (left, top) = (
        fixed(x0, physical.0, logical.0),
        fixed(y0, physical.1, logical.1),
    );
    let (right, bottom) = (
        fixed(x1, physical.0, logical.0),
        fixed(y1, physical.1, logical.1),
    );
    let px = (left.floor() as i32 - 1).max(0);
    let py = (top.floor() as i32 - 1).max(0);
    let pr = (right.ceil() as u32 + 1).min(physical.0);
    let pb = (bottom.ceil() as u32 + 1).min(physical.1);
    TileGeometry {
        logical: (x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32),
        pixels: RectPx::new(px, py, pr - px as u32, pb - py as u32),
        source: (
            left - px as f64,
            top - py as f64,
            right - left,
            bottom - top,
        ),
    }
}

impl Scene {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        connection: &Connection,
        compositor: CompositorState,
        subcompositor: SubcompositorState,
        viewporter: WpViewporter,
        shm: &Shm,
        parent: &WlSurface,
        source: &ShmImage,
        logical: (u32, u32),
        dark: bool,
        hud: &babry::hud::LoadedHud,
        qh: &QueueHandle<NativeEditor>,
    ) -> Result<Self, String> {
        let physical = (source.width(), source.height());
        let scale = physical.0 as f32 / logical.0.max(1) as f32;
        // 找到最小的逻辑步长，使其乘以缩放后正好是整数物理像素（1.25 倍时为 4）。
        let step_x = logical.0 / gcd(physical.0, logical.0).max(1);
        let step_y = logical.1 / gcd(physical.1, logical.1).max(1);
        let lcm = step_x / gcd(step_x, step_y).max(1) * step_y;
        let step = if (1..=24).contains(&lcm) { lcm } else { 1 };

        // 截图 memfd 直接成为主表面缓冲区；不额外复制显示帧。
        let screenshot_pool = shm
            .wl_shm()
            .create_pool(source.fd(), source.len() as i32, qh, ());
        let screenshot = screenshot_pool.create_buffer(
            0,
            physical.0 as i32,
            physical.1 as i32,
            source.stride() as i32,
            wl_shm::Format::Xrgb8888,
            qh,
            (),
        );
        parent.attach(Some(&screenshot), 0, 0);
        parent.damage_buffer(0, 0, physical.0 as i32, physical.1 as i32);

        // 纯色平面共用 1×1 缓冲区，由视口拉伸；预乘 BGRA。
        let mut solid_pool =
            RawPool::new(64, shm).map_err(|error| format!("无法创建纯色缓冲区: {error}"))?;
        let border_rgba = hud.selection_border(dark);
        let border_bgra = [
            border_rgba[2],
            border_rgba[1],
            border_rgba[0],
            border_rgba[3],
        ];
        let colors: [[u8; 4]; 3] = [[0, 0, 0, 0x99], border_bgra, [0xff, 0xc8, 0x9d, 0xff]];
        for (index, color) in colors.iter().enumerate() {
            solid_pool.mmap()[index * 4..index * 4 + 4].copy_from_slice(color);
        }
        let mut solid = |index: i32| {
            solid_pool.create_buffer(index * 4, 1, 1, 4, wl_shm::Format::Argb8888, (), qh)
        };
        let mask_buffer = solid(0);
        let border_buffer = solid(1);
        let caret_buffer = solid(2);

        let mut panel_pool = SlotPool::new(512 * 1024, shm)
            .map_err(|error| format!("无法创建界面共享内存: {error}"))?;
        let mut handle_sprites = Vec::new();
        {
            let (w, h) = (11, 11);
            let size = (
                (w as f32 * scale).ceil() as u32,
                (h as f32 * scale).ceil() as u32,
            );
            let (buffer, canvas) = panel_pool
                .create_buffer(
                    size.0 as i32,
                    size.1 as i32,
                    size.0 as i32 * 4,
                    wl_shm::Format::Argb8888,
                )
                .map_err(|error| format!("无法创建手柄缓冲区: {error}"))?;
            canvas.fill(0);
            hud.draw_handle(
                canvas,
                size,
                tiny_skia::Transform::from_scale(
                    size.0 as f32 / w as f32,
                    size.1 as f32 / h as f32,
                ),
                BoxF {
                    x: 1.0,
                    y: 1.0,
                    width: 9.0,
                    height: 9.0,
                },
                dark,
            )?;
            rgba_to_bgra(canvas);
            handle_sprites.push((buffer, (w, h)));
        }

        let plane = || Plane::new(&compositor, &subcompositor, &viewporter, parent, qh);
        let panel = || -> Result<Panel, String> {
            Ok(Panel {
                plane: plane()?,
                buffers: Vec::new(),
                size: (0, 0),
            })
        };
        // 创建顺序即叠放顺序（自下而上）；标注瓦片稍后插入到遮罩之下。
        let masks = (0..4).map(|_| plane()).collect::<Result<Vec<_>, _>>()?;
        let borders = (0..4).map(|_| plane()).collect::<Result<Vec<_>, _>>()?;
        let handles = (0..4).map(|_| plane()).collect::<Result<Vec<_>, _>>()?;
        let label = panel()?;
        let toolbar = panel()?;
        let menu = panel()?;
        let tooltip = panel()?;
        let caret = plane()?;
        let error = panel()?;
        let tiles = Tiles::new(shm, connection.display(), logical, scale, step)?;
        Ok(Self {
            logical,
            physical,
            scale,
            step: step as i32,
            compositor,
            subcompositor,
            viewporter,
            parent: parent.clone(),
            _screenshot_pool: screenshot_pool,
            _screenshot: screenshot,
            _solid_pool: solid_pool,
            mask_buffer,
            border_buffer,
            caret_buffer,
            panel_pool,
            handle_sprites,
            masks,
            borders,
            handles,
            label,
            toolbar,
            menu,
            tooltip,
            caret,
            error,
            tiles,
            preview_cache: marks::PreviewCache::default(),
            label_key: None,
            snap_motion: SnapMotion::default(),
            toolbar_key: None,
            menu_key: None,
            tooltip_key: None,
            error_key: None,
        })
    }

    /// 界面控件对齐的逻辑网格步长。
    /// 销毁全部子表面，主表面之后改由调用方直接显示（长截图切换到整帧合成）。
    pub fn destroy(self) -> (CompositorState, WpViewporter) {
        let planes = self
            .masks
            .into_iter()
            .chain(self.borders)
            .chain(self.handles)
            .chain([
                self.label.plane,
                self.toolbar.plane,
                self.menu.plane,
                self.tooltip.plane,
                self.caret,
                self.error.plane,
            ])
            .chain(
                self.tiles
                    .tiles
                    .into_iter()
                    .flatten()
                    .map(|tile| tile.plane),
            );
        for plane in planes {
            plane.destroy();
        }
        (self.compositor, self.viewporter)
    }

    pub fn grid(&self) -> f32 {
        self.step as f32
    }

    /// 控件盒外扩阴影边距后对齐到网格，得到平面矩形。
    fn panel_rect(&self, b: BoxF, margin: f32) -> IRect {
        let step = self.step as f32;
        let margin = (margin / step).ceil() * step;
        let x = ((b.x - margin) / step).floor() * step;
        let y = ((b.y - margin) / step).floor() * step;
        let right = ((b.x + b.width + margin) / step).ceil() * step;
        let bottom = ((b.y + b.height + margin) / step).ceil() * step;
        (x as i32, y as i32, (right - x) as i32, (bottom - y) as i32)
    }

    fn physical_size(&self, rect: IRect) -> (u32, u32) {
        (
            ((rect.2 as f32 * self.scale).round() as u32).max(1),
            ((rect.3 as f32 * self.scale).round() as u32).max(1),
        )
    }

    pub fn tile_released(&mut self, slot: usize, qh: &QueueHandle<NativeEditor>) {
        self.tiles.released(slot, qh);
    }

    pub fn tile_retired(&mut self, slot: usize) {
        self.tiles.reclaim(slot);
    }

    /// 标记物理像素范围内的标注瓦片需要重绘。
    pub fn damage(&mut self, rect: RectPx) {
        let t = &mut self.tiles;
        let sx = t.logical as f64 * self.physical.0 as f64 / self.logical.0 as f64;
        let sy = t.logical as f64 * self.physical.1 as f64 / self.logical.1 as f64;
        // 四周采样边距也受相邻笔迹影响，损伤范围相应扩大 1 个物理像素。
        let x0 = (rect.x.saturating_sub(1).max(0) as f64 / sx).floor() as u32;
        let y0 = (rect.y.saturating_sub(1).max(0) as f64 / sy).floor() as u32;
        let x1 = ((rect.right().saturating_add(1).max(0) as f64 / sx).ceil() as u32).min(t.cols);
        let y1 = ((rect.bottom().saturating_add(1).max(0) as f64 / sy).ceil() as u32).min(t.rows);
        for row in y0..y1 {
            for col in x0..x1 {
                t.pending.insert((row * t.cols + col) as usize);
            }
        }
    }

    fn tile_rects(&self, index: usize) -> TileGeometry {
        tile_geometry(self.logical, self.physical, self.tiles.logical, index)
    }
}

impl ToolbarKey {
    fn new(
        ui: &EditorUi,
        logical: (u32, u32),
        s: BoxF,
        rect: IRect,
        backdrop_sel: Option<RectPx>,
    ) -> Self {
        let range = ui.value_range();
        Self {
            tool: ui.tool,
            shape: ui.shape,
            effect: ui.effect,
            color: ui.color,
            value: ui.value(),
            min: range.min,
            max: range.max,
            strength: ui.active_strength(),
            next_number: ui.next_number,
            ocr_enabled: ui.ocr_enabled,
            ocr_busy: ui.ocr_busy,
            longshot: ui.longshot,
            dark: ui.dark,
            colors_open: ui.menu == Some(native_ui::Menu::Colors),
            hovered: ui.hit(logical, s, ui.pointer),
            pressed: ui.pressed,
            number_input: ui.number_input.clone(),
            rect,
            backdrop_sel,
        }
    }
}

impl Scene {
    fn backdrop_selection_key(
        &self,
        needs_backdrop: bool,
        rect: IRect,
        selection: RectPx,
    ) -> Option<RectPx> {
        if !needs_backdrop {
            return None;
        }
        let sx = self.physical.0 as f32 / self.logical.0.max(1) as f32;
        let sy = self.physical.1 as f32 / self.logical.1.max(1) as f32;
        let pad = (24.0 * sx.max(sy)).ceil() as i32;
        let x0 = ((rect.0 as f32 * sx).floor() as i32 - pad).max(0);
        let y0 = ((rect.1 as f32 * sy).floor() as i32 - pad).max(0);
        let x1 =
            (((rect.0 + rect.2) as f32 * sx).ceil() as i32 + pad).min(self.physical.0 as i32);
        let y1 =
            (((rect.1 + rect.3) as f32 * sy).ceil() as i32 + pad).min(self.physical.1 as i32);
        let panel_phys = RectPx::new(
            x0,
            y0,
            (x1 - x0).max(0) as u32,
            (y1 - y0).max(0) as u32,
        );
        marks::intersect(selection, panel_phys)
    }

    /// 返回 (需要提交父表面, 本帧已完成, 局部失败提示)。
    /// 缓冲区仍被合成器占用时对应内容保持待绘制，release 后再次调用即可。
    pub fn update(
        &mut self,
        input: SceneInput<'_>,
        qh: &QueueHandle<NativeEditor>,
    ) -> Result<(bool, bool, Option<String>), String> {
        let SceneInput {
            selection,
            label,
            ui,
            marks,
            committed,
            history_epoch,
            source,
            fonts,
            preview,
            caret,
        } = input;
        self.tiles.preview = preview;
        self.preview_cache.prepare(history_epoch);
        let s = native_ui::logical_selection(selection, self.physical, self.logical);
        let backdrop = Backdrop::Shm {
            source,
            selection,
            physical: self.physical,
            logical: self.logical,
        };
        let active = label.as_ref().is_some_and(|(_, snap)| *snap);
        let ease = self.snap_motion.update(selection, active, Instant::now());
        let mut changed = self.place_selection(s, (3. * ease).round() as i32, &ui.hud);
        let mut complete = true;
        let scale = self.scale;
        let shadow_margin = ui.hud.shadow_margin();
        let needs_backdrop = ui.hud.needs_backdrop();
        let panel_backdrop = needs_backdrop.then_some(backdrop);

        if let Some((text, snapped)) = label {
            let b = native_ui::selection_label_box(s, &text, fonts, ui, self.logical);
            let rect = self.panel_rect(b, shadow_margin);
            let backdrop_sel = self.backdrop_selection_key(needs_backdrop, rect, selection);
            let key = (text.clone(), snapped, ui.dark, rect, backdrop_sel);
            if self.label_key.as_ref() != Some(&key) {
                let size = self.physical_size(rect);
                let transform = native_ui::plane_transform((rect.0 as f32, rect.1 as f32), scale);
                if self
                    .label
                    .render(&mut self.panel_pool, rect, size, |bytes, size| {
                        ui.hud.draw_label(
                            bytes,
                            size,
                            transform,
                            b,
                            &text,
                            fonts,
                            panel_backdrop,
                            ui.dark,
                            snapped,
                        )
                    })?
                {
                    self.label_key = Some(key);
                    changed = true;
                } else {
                    complete = false;
                }
            }
            // 仅改变缓存标签的位置，不在过渡期间每帧重新光栅化文字。
            if complete {
                let offset = if b.y < s.y { 6. } else { -6. };
                changed |= self
                    .label
                    .plane
                    .move_to(rect.0, rect.1 + (offset * ease).round() as i32);
            }
        } else {
            changed |= self.label.hide();
            self.label_key = None;
        }

        if ui.editing && !ui.picker.sampling {
            let b = ui.toolbar(self.logical, s);
            let rect = self.panel_rect(b, shadow_margin);
            let backdrop_sel = self.backdrop_selection_key(needs_backdrop, rect, selection);
            let key = ToolbarKey::new(ui, self.logical, s, rect, backdrop_sel);
            if self.toolbar_key.as_ref() != Some(&key) {
                let size = self.physical_size(rect);
                let transform = native_ui::plane_transform((rect.0 as f32, rect.1 as f32), scale);
                let logical = self.logical;
                if self
                    .toolbar
                    .render(&mut self.panel_pool, rect, size, |bytes, size| {
                        native_ui::draw_toolbar(
                            bytes,
                            size,
                            transform,
                            logical,
                            s,
                            ui,
                            fonts,
                            panel_backdrop,
                        )
                    })?
                {
                    self.toolbar_key = Some(key);
                    changed = true;
                } else {
                    complete = false;
                }
            }
        } else {
            changed |= self.toolbar.hide();
            self.toolbar_key = None;
        }

        if let (true, Some(menu)) = (ui.editing, ui.menu) {
            let b = ui.menu_box(self.logical, s, menu);
            let rect = self.panel_rect(b, shadow_margin);
            let backdrop_sel = self.backdrop_selection_key(needs_backdrop, rect, selection);
            let key = (
                ToolbarKey::new(ui, self.logical, s, rect, backdrop_sel),
                menu,
                ui.picker.clone(),
            );
            if self.menu_key.as_ref() != Some(&key) {
                let size = self.physical_size(rect);
                let transform = native_ui::plane_transform((rect.0 as f32, rect.1 as f32), scale);
                let logical = self.logical;
                if self
                    .menu
                    .render(&mut self.panel_pool, rect, size, |bytes, size| {
                        native_ui::draw_menu(
                            bytes,
                            size,
                            transform,
                            logical,
                            s,
                            ui,
                            fonts,
                            panel_backdrop,
                        )
                    })?
                {
                    self.menu_key = Some(key);
                    changed = true;
                } else {
                    complete = false;
                }
            }
        } else {
            changed |= self.menu.hide();
            self.menu_key = None;
        }

        if let Some((b, label)) = ui.popup(self.logical, s, fonts) {
            let rect = self.panel_rect(b, shadow_margin);
            let backdrop_sel = self.backdrop_selection_key(needs_backdrop, rect, selection);
            let key = (label.clone(), ui.dark, rect, backdrop_sel);
            if self.tooltip_key.as_ref() != Some(&key) {
                let size = self.physical_size(rect);
                let transform = native_ui::plane_transform((rect.0 as f32, rect.1 as f32), scale);
                if self
                    .tooltip
                    .render(&mut self.panel_pool, rect, size, |bytes, size| {
                        native_ui::draw_popup(
                            bytes,
                            size,
                            transform,
                            b,
                            label,
                            fonts,
                            panel_backdrop,
                            ui,
                        )
                    })?
                {
                    self.tooltip_key = Some(key);
                    changed = true;
                } else {
                    complete = false;
                }
            }
        } else {
            changed |= self.tooltip.hide();
            self.tooltip_key = None;
        }

        changed |= match caret {
            Some(c) => {
                let x = (c.x as f32 / scale).floor() as i32;
                let y = (c.y as f32 / scale).floor() as i32;
                let h = ((c.height as f32 / scale).ceil() as i32).max(8);
                self.caret.show_solid(&self.caret_buffer, (x, y, 2, h))
            }
            None => self.caret.hide(),
        };

        if let Some((message, kind)) = ui.active_banner() {
            let b = ui.hud.banner_box(self.logical, message, fonts, self.grid());
            let rect = self.panel_rect(b, shadow_margin);
            let backdrop_sel = self.backdrop_selection_key(needs_backdrop, rect, selection);
            let key = (message.to_string(), kind, ui.dark, rect, backdrop_sel);
            if self.error_key.as_ref() != Some(&key) {
                let size = self.physical_size(rect);
                let transform = native_ui::plane_transform((rect.0 as f32, rect.1 as f32), scale);
                if self
                    .error
                    .render(&mut self.panel_pool, rect, size, |bytes, size| {
                        ui.hud.draw_notice(
                            bytes,
                            size,
                            transform,
                            b,
                            message,
                            kind,
                            fonts,
                            panel_backdrop,
                            ui.dark,
                        )
                    })?
                {
                    self.error_key = Some(key);
                    changed = true;
                } else {
                    complete = false;
                }
            }
        } else {
            changed |= self.error.hide();
            self.error_key = None;
        }

        let pending: Vec<usize> = self.tiles.pending.iter().copied().collect();
        let mut preview_error = None;
        for index in pending {
            match self.render_tile(index, marks, committed, source, fonts, qh) {
                Ok(Some(tile_changed)) => {
                    self.tiles.pending.remove(&index);
                    changed |= tile_changed;
                }
                Ok(None) => {}
                Err(error) => {
                    // 保留上一张瓦片，等待下一次编辑。不能卡在无效重试中或直接退出编辑器。
                    self.tiles.pending.remove(&index);
                    preview_error.get_or_insert(error);
                }
            }
        }
        complete &= self.tiles.pending.is_empty();
        if !preview {
            for slot in 0..self.tiles.slots.len() {
                let attached = self.tiles.tiles[slot / 2]
                    .as_ref()
                    .and_then(|tile| tile.attached);
                if attached != Some(slot) {
                    self.tiles.release_slot(slot, qh);
                }
            }
        }
        Ok((changed, complete, preview_error))
    }

    pub fn animating(&self) -> bool {
        self.snap_motion.started.is_some()
    }

    fn place_selection(&mut self, s: BoxF, pulse: i32, hud: &babry::hud::LoadedHud) -> bool {
        let (lw, lh) = (self.logical.0 as i32, self.logical.1 as i32);
        let l = (s.x.floor() as i32).clamp(0, lw);
        let t = (s.y.floor() as i32).clamp(0, lh);
        let r = ((s.x + s.width).ceil() as i32).clamp(l, lw);
        let b = ((s.y + s.height).ceil() as i32).clamp(t, lh);
        let masks = [
            (0, 0, lw, t),
            (0, b, lw, lh - b),
            (0, t, l, b - t),
            (r, t, lw - r, b - t),
        ];
        let borders = [
            (l - 1, t - 1, r - l + 2, 2),
            (l - 1, b - 1, r - l + 2, 2),
            (l - 1, t - 1, 2, b - t + 2),
            (r - 1, t - 1, 2, b - t + 2),
        ];
        let mut changed = false;
        for (plane, rect) in self.masks.iter_mut().zip(masks) {
            changed |= plane.show_solid(&self.mask_buffer, rect);
        }
        for (plane, rect) in self.borders.iter_mut().zip(borders) {
            changed |= plane.show_solid(&self.border_buffer, rect);
        }
        let (buffer, size) = &self.handle_sprites[0];
        for (plane, b) in self.handles.iter_mut().zip(hud.handle_boxes(s)) {
            // 四角方块手柄在 4 个角平面间共享且从不重写，直接附加 wl_buffer。
            changed |= plane.show_solid(
                buffer.wl_buffer(),
                (
                    (b.x - 1.0).round() as i32 - pulse,
                    (b.y - 1.0).round() as i32 - pulse,
                    size.0 + pulse * 2,
                    size.1 + pulse * 2,
                ),
            );
        }
        changed
    }

    /// 返回 `None` 表示两个槽位都被合成器占用，需要稍后重试。
    fn render_tile(
        &mut self,
        index: usize,
        marks: &[Mark],
        committed: usize,
        source: &ShmImage,
        fonts: &mut Fonts,
        qh: &QueueHandle<NativeEditor>,
    ) -> Result<Option<bool>, String> {
        let TileGeometry {
            logical,
            pixels: physical,
            source: (source_x, source_y, source_w, source_h),
        } = self.tile_rects(index);
        if physical.width == 0 || physical.height == 0 {
            return Ok(Some(false));
        }
        let hit = marks.iter().any(|mark| {
            mark.bounds()
                .and_then(|b| marks::intersect(b, physical))
                .is_some()
        });
        if !hit {
            return Ok(Some(self.clear_tile(index, qh)));
        }
        let attached = self.tiles.tiles[index]
            .as_ref()
            .and_then(|tile| tile.attached);
        let Some(slot) = (index * 2..index * 2 + 2).find(|&slot| {
            !self.tiles.slots[slot].busy
                && !self.tiles.slots[slot].retiring
                && Some(slot) != attached
        }) else {
            return Ok(None);
        };
        let (w, h) = (physical.width, physical.height);
        let offset = slot * self.tiles.slot_bytes;
        let len = w as usize * h as usize * 4;
        self.tiles.slots[slot].resident = true;
        let empty = {
            let canvas = &mut self.tiles.pool.mmap()[offset..offset + len];
            canvas.fill(0);
            let mut pixmap = PixmapMut::from_bytes(canvas, w, h).ok_or("瓦片尺寸无效")?;
            let (stable, overlay) = marks.split_at(committed);
            self.preview_cache.render_layer(
                &mut pixmap,
                (physical.x, physical.y),
                stable,
                overlay,
                source,
                fonts,
            )?;
            let canvas = &mut self.tiles.pool.mmap()[offset..offset + len];
            let empty = canvas.chunks_exact(4).all(|pixel| pixel[3] == 0);
            if !empty {
                rgba_to_bgra(canvas);
            }
            empty
        };
        if empty {
            if !self.tiles.preview || self.tiles.slots[slot].buffer.is_none() {
                self.tiles.release_slot(slot, qh);
            }
            return Ok(Some(self.clear_tile(index, qh)));
        }
        if self.tiles.tiles[index].is_none() {
            let plane = Plane::new(
                &self.compositor,
                &self.subcompositor,
                &self.viewporter,
                &self.parent,
                qh,
            )?;
            plane.subsurface.place_below(&self.masks[0].surface);
            self.tiles.tiles[index] = Some(Tile {
                plane,
                attached: None,
            });
        }
        let buffer = self.tiles.slots[slot]
            .buffer
            .get_or_insert_with(|| {
                self.tiles.pool.create_buffer(
                    offset as i32,
                    w as i32,
                    h as i32,
                    w as i32 * 4,
                    wl_shm::Format::Argb8888,
                    TileSlot(slot),
                    qh,
                )
            })
            .clone();
        let tile = self.tiles.tiles[index].as_mut().expect("瓦片刚刚创建");
        tile.plane.surface.attach(Some(&buffer), 0, 0);
        tile.plane.surface.damage_buffer(0, 0, w as i32, h as i32);
        if !tile.plane.shown {
            // 以整屏的同一套物理坐标采样，不能分别把每个取整后的瓦片拉伸。
            tile.plane
                .viewport
                .set_source(source_x, source_y, source_w, source_h);
            tile.plane.viewport.set_destination(logical.2, logical.3);
            tile.plane.geometry.2 = logical.2;
            tile.plane.geometry.3 = logical.3;
            tile.plane.shown = true;
        }
        tile.plane.move_to(logical.0, logical.1);
        tile.plane.surface.commit();
        tile.attached = Some(slot);
        self.tiles.slots[slot].busy = true;
        Ok(Some(true))
    }

    fn clear_tile(&mut self, index: usize, qh: &QueueHandle<NativeEditor>) -> bool {
        let Some(tile) = self.tiles.tiles[index].as_mut() else {
            return false;
        };
        let changed = tile.plane.hide();
        tile.attached = None;
        if !self.tiles.preview {
            for slot in index * 2..index * 2 + 2 {
                self.tiles.release_slot(slot, qh);
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_motion_restarts_on_a_new_target_and_stops_while_dragging() {
        let a = RectPx::new(10, 20, 70, 100);
        let b = RectPx::new(100, 100, 400, 200);
        let mut animation = SnapMotion::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(animation.update(a, true, start), 0.);
        assert_eq!(
            animation.update(RectPx { x: a.x + 1, ..a }, true, at(5)),
            0.
        );
        assert_eq!(animation.update(b, true, at(10)), 1.);
        assert_eq!(animation.update(b, true, at(65)), 0.25);
        assert_eq!(animation.update(a, true, at(70)), 1.);
        assert_eq!(animation.update(a, true, at(180)), 0.);
        assert!(animation.started.is_none());
        assert_eq!(animation.update(b, true, at(190)), 1.);
        assert_eq!(animation.update(b, false, at(195)), 0.);
        assert!(animation.started.is_none());
    }

    #[test]
    fn fractional_tiles_share_quantized_edges_and_keep_sampling_pixels() {
        for (logical, physical) in [
            ((1867u32, 1167u32), (2240u32, 1400u32)),
            ((2048, 1152), (2560, 1440)),
            ((1024, 640), (1280, 800)),
            ((2560, 1440), (2560, 1440)),
        ] {
            let size = 215;
            let cols = logical.0.div_ceil(size);
            let rows = logical.1.div_ceil(size);
            for index in 0..(cols * rows) as usize {
                let t = tile_geometry(logical, physical, size, index);
                let (x, y, w, h) = t.source;
                assert!(x >= 0.0 && y >= 0.0);
                assert!(x + w <= f64::from(t.pixels.width));
                assert!(y + h <= f64::from(t.pixels.height));
                assert!(t.pixels.x >= 0 && t.pixels.y >= 0);
                assert!(t.pixels.right() <= physical.0 as i32);
                assert!(t.pixels.bottom() <= physical.1 as i32);
                if index as u32 % cols + 1 < cols {
                    let next = tile_geometry(logical, physical, size, index + 1);
                    let right = f64::from(t.pixels.x) + x + w;
                    let left = f64::from(next.pixels.x) + next.source.0;
                    assert_eq!(right, left, "horizontal seam at {index}");
                }
                if index as u32 / cols + 1 < rows {
                    let next = tile_geometry(logical, physical, size, index + cols as usize);
                    let bottom = f64::from(t.pixels.y) + y + h;
                    let top = f64::from(next.pixels.y) + next.source.1;
                    assert_eq!(bottom, top, "vertical seam at {index}");
                }
            }
        }
    }
}
