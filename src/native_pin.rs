//! 原生贴图：PNG 逐行解码进 memfd，同一块内存直接作为 wl_shm 缓冲区。
//!
//! 缩放和拉伸只改变 wp_viewport 目标尺寸，不在 CPU 上重采样，也不保留第二份图像。
use crate::{
    clip_pin,
    compositor::{self, Backend},
    config,
    core::RectPx,
    export,
    font::Fonts,
    hud::LoadedHud,
    shm_image::ShmImage,
};
use smithay_client_toolkit::reexports::client::{
    Connection, QueueHandle, delegate_noop,
    globals::registry_queue_init,
    protocol::{
        wl_buffer::WlBuffer, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_shm_pool,
        wl_subsurface::WlSubsurface, wl_surface,
    },
};
use smithay_client_toolkit::reexports::protocols::wp::{
    cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
    viewporter::client::{wp_viewport, wp_viewporter},
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm, delegate_subcompositor,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{
            PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager,
        },
    },
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
    subcompositor::SubcompositorState,
};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// 右键菜单项；“关闭贴图”只移除悬浮窗口，不删除磁盘上的图片。
pub const MENU_ITEMS: [&str; 4] = ["复制图片", "另存为…", "编辑", "关闭贴图"];

/// 贴图外框 1px 描边色（`wl_shm::Format::Argb8888` 预乘小端 `[B, G, R, A]`）。
const BORDER_PIXEL: [u8; 4] = [131, 121, 115, 245];
const DOUBLE_CLICK_MS: u64 = 350;

struct ContextMenu {
    layer: LayerSurface,
    viewport: wp_viewport::WpViewport,
    pool: SlotPool,
    buffer: Option<Buffer>,
    /// 表面逻辑尺寸（含阴影留白）。
    size: (u32, u32),
    hover: Option<usize>,
    configured: bool,
}

struct BorderStrip {
    surface: wl_surface::WlSurface,
    subsurface: WlSubsurface,
    viewport: wp_viewport::WpViewport,
    shown: bool,
    rect: (i32, i32, i32, i32),
}

impl BorderStrip {
    fn new(
        compositor: &CompositorState,
        subcompositor: &SubcompositorState,
        viewporter: &wp_viewporter::WpViewporter,
        parent: &wl_surface::WlSurface,
        qh: &QueueHandle<Pin>,
    ) -> Result<Self, String> {
        let (subsurface, surface) = subcompositor.create_subsurface(parent.clone(), qh);
        // 空输入区域：让指针缩放与拖动命中直接落到主贴图表面边缘。
        let region = Region::new(compositor).map_err(|e| e.to_string())?;
        surface.set_input_region(Some(region.wl_region()));
        let viewport = viewporter.get_viewport(&surface, qh, ());
        Ok(Self {
            surface,
            subsurface,
            viewport,
            shown: false,
            rect: (i32::MIN, i32::MIN, 0, 0),
        })
    }

    fn show(&mut self, buffer: &WlBuffer, rect: (i32, i32, i32, i32)) {
        if rect.2 <= 0 || rect.3 <= 0 {
            if self.shown {
                self.surface.attach(None, 0, 0);
                self.surface.commit();
                self.shown = false;
                self.rect = (i32::MIN, i32::MIN, 0, 0);
            }
            return;
        }
        let mut commit = false;
        if !self.shown {
            self.surface.attach(Some(buffer), 0, 0);
            self.surface.damage_buffer(0, 0, 1, 1);
            self.shown = true;
            commit = true;
        }
        if (rect.0, rect.1) != (self.rect.0, self.rect.1) {
            self.subsurface.set_position(rect.0, rect.1);
            self.rect.0 = rect.0;
            self.rect.1 = rect.1;
        }
        if (rect.2, rect.3) != (self.rect.2, self.rect.3) {
            self.viewport.set_destination(rect.2, rect.3);
            self.rect.2 = rect.2;
            self.rect.3 = rect.3;
            commit = true;
        }
        if commit {
            self.surface.commit();
        }
    }
}

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
const MIN_PIN_SIZE: f64 = 64.0;
const RESIZE_EDGE_DISTANCE: f64 = 14.0;

/// niri 的隐式抓取固定使用按下时的表面坐标；KWin/Hyprland 使用移动后的表面坐标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PointerCoordinates {
    Grab,
    Surface,
}

#[derive(Clone, Copy, Debug)]
struct Drag {
    grab: (f64, f64),
    geometry: (i32, i32, u32, u32),
    /// (左, 上, 右, 下) 是否随指针移动；全部为 false 表示移动贴图。
    edges: (bool, bool, bool, bool),
    moved: bool,
}

pub fn run_surface(path: &Path, output: Option<String>) -> Result<(), String> {
    run_surface_with_cleanup(path, output, false)
}

pub fn run_surface_with_cleanup(
    path: &Path,
    output: Option<String>,
    cleanup_on_exit: bool,
) -> Result<(), String> {
    run_prepared(path, output, cleanup_on_exit, clip_pin::load_image(path)?)
}

pub fn run_prepared(
    path: &Path,
    output: Option<String>,
    cleanup_on_exit: bool,
    image: ShmImage,
) -> Result<(), String> {
    let outputs = compositor::outputs()?;
    let selected = compositor::select_output(&outputs, output.as_deref())?;
    let coordinates = if Backend::detect().ok() == Some(Backend::Niri) {
        PointerCoordinates::Grab
    } else {
        PointerCoordinates::Surface
    };
    let connection = Connection::connect_to_env().map_err(|e| format!("无法连接 Wayland: {e}"))?;
    let (globals, mut queue) = registry_queue_init::<Pin>(&connection)
        .map_err(|e| format!("读取 Wayland 全局对象失败: {e}"))?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).map_err(|e| e.to_string())?;
    let subcompositor = SubcompositorState::bind(compositor.wl_compositor().clone(), &globals, &qh)
        .map_err(|e| e.to_string())?;
    let shell = LayerShell::bind(&globals, &qh).map_err(|e| e.to_string())?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| e.to_string())?;
    let viewporter: wp_viewporter::WpViewporter = globals
        .bind(&qh, 1..=1, ())
        .map_err(|e| format!("合成器缺少 wp_viewporter: {e}"))?;
    let cursor_manager = CursorShapeManager::bind(&globals, &qh).ok();
    let path = path.to_path_buf();

    // 按物理像素 1:1 显示，超出屏幕时等比缩小。
    let natural = (
        f64::from(image.width()) / f64::from(selected.scale),
        f64::from(image.height()) / f64::from(selected.scale),
    );
    let fit = (f64::from(selected.width) / natural.0)
        .min(f64::from(selected.height) / natural.1)
        .min(1.0);
    let width = (natural.0 * fit).round().max(1.0) as u32;
    let height = (natural.1 * fit).round().max(1.0) as u32;
    let x = (selected.width.saturating_sub(width) / 2) as i32;
    let y = (selected.height.saturating_sub(height) / 2) as i32;

    let surface = compositor.create_surface(&qh);
    let viewport = viewporter.get_viewport(&surface, &qh, ());
    viewport.set_destination(width as i32, height as i32);
    let border_strips = [
        BorderStrip::new(&compositor, &subcompositor, &viewporter, &surface, &qh)?,
        BorderStrip::new(&compositor, &subcompositor, &viewporter, &surface, &qh)?,
        BorderStrip::new(&compositor, &subcompositor, &viewporter, &surface, &qh)?,
        BorderStrip::new(&compositor, &subcompositor, &viewporter, &surface, &qh)?,
    ];
    let mut border_pool = SlotPool::new(64, &shm).map_err(|e| e.to_string())?;
    let (border_buffer, border_bytes) = border_pool
        .create_buffer(1, 1, 4, wl_shm::Format::Argb8888)
        .map_err(|e| e.to_string())?;
    // 1×1 像素只有 4 字节，其余是 SlotPool 给槽加的对齐填充。
    border_bytes[..BORDER_PIXEL.len()].copy_from_slice(&BORDER_PIXEL);

    let bound_output = compositor::bind_output(&connection, &selected.name)?;
    let layer = shell.create_layer_surface(
        &qh,
        surface,
        Layer::Top,
        Some("babry-pin"),
        Some(&bound_output.output),
    );
    layer.set_anchor(Anchor::TOP | Anchor::LEFT);
    layer.set_size(width, height);
    layer.set_margin(y, 0, 0, x);
    layer.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
    layer.commit();
    let pool = shm
        .wl_shm()
        .create_pool(image.fd(), image.len() as i32, &qh, ());
    let format = if image.has_alpha() {
        wl_shm::Format::Argb8888
    } else {
        wl_shm::Format::Xrgb8888
    };
    let buffer = pool.create_buffer(
        0,
        image.width() as i32,
        image.height() as i32,
        image.stride() as i32,
        format,
        &qh,
        (),
    );
    let dark = crate::config::resolve_appearance()
        .map(|a| a.is_dark())
        .unwrap_or(true);
    let mut pin = Pin {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        shm,
        qh: qh.clone(),
        layer,
        viewport,
        _viewporter: viewporter,
        pool,
        buffer,
        image,
        output_name: selected.name,
        _output: bound_output,
        x,
        y,
        width,
        height,
        base: (width, height),
        screen: (selected.width, selected.height),
        coordinates,
        drag: None,
        pointer: None,
        keyboard: None,
        cursor_manager,
        cursor_device: None,
        cursor_serial: 0,
        cursor_shape: None,
        ctrl: false,
        shift: false,
        turns: 0,
        last_click: None,
        configured: false,
        exit: false,
        compositor,
        _subcompositor: subcompositor,
        shell,
        scale: selected.scale.max(1.0),
        path: path.clone(),
        cleanup_path: cleanup_on_exit.then_some(path),
        _border_pool: border_pool,
        border_buffer,
        border_strips,
        menu: None,
        fonts: Fonts::from_system_config(),
        hud: LoadedHud::from_system_config(),
        dark,
    };
    while !pin.exit {
        queue
            .blocking_dispatch(&mut pin)
            .map_err(|e| format!("贴图 Wayland 事件失败: {e}"))?;
    }
    if let Some(temp_path) = pin.cleanup_path.take() {
        let _ = std::fs::remove_file(temp_path);
    }
    Ok(())
}

struct Pin {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    shm: Shm,
    qh: QueueHandle<Self>,
    layer: LayerSurface,
    viewport: wp_viewport::WpViewport,
    _viewporter: wp_viewporter::WpViewporter,
    pool: wl_shm_pool::WlShmPool,
    buffer: WlBuffer,
    image: ShmImage,
    output_name: String,
    _output: compositor::BoundOutput,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    base: (u32, u32),
    screen: (u32, u32),
    coordinates: PointerCoordinates,
    drag: Option<Drag>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    cursor_manager: Option<CursorShapeManager>,
    cursor_device: Option<WpCursorShapeDeviceV1>,
    cursor_serial: u32,
    cursor_shape: Option<Shape>,
    ctrl: bool,
    shift: bool,
    turns: u8,
    last_click: Option<(Instant, (f64, f64))>,
    configured: bool,
    exit: bool,
    compositor: CompositorState,
    _subcompositor: SubcompositorState,
    shell: LayerShell,
    scale: f32,
    path: PathBuf,
    cleanup_path: Option<PathBuf>,
    _border_pool: SlotPool,
    border_buffer: Buffer,
    border_strips: [BorderStrip; 4],
    menu: Option<ContextMenu>,
    fonts: Fonts,
    hud: LoadedHud,
    dark: bool,
}

/// 快速保存到配置的默认保存目录，并返回最终文件路径。
pub fn save_to_default_dir(path: &Path) -> Result<PathBuf, String> {
    let dir = config::resolve_save_dir(None)?;
    let format = config::resolve_save_format()?;
    let target = config::output_path_for(&dir, format)?;
    export::convert_image_file(path, &target, format, export::SaveMode::Unique)
}

/// 启动外部 Babry 编辑器重编辑贴图。
pub fn spawn_edit(path: &Path, output: Option<&str>, temp_source: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut command = Command::new(exe);
    if let Some(name) = output {
        command.args(["--output", name]);
    }
    command
        .arg(if temp_source { "--edit-temp" } else { "--edit" })
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("无法启动编辑器: {e}"))?;
    Ok(())
}

/// 导出当前 `ShmImage`（含旋转）到临时 PNG，供复制、保存或重编辑使用。
pub fn write_shm_temp_png(image: &ShmImage, fonts: &mut Fonts) -> Result<PathBuf, String> {
    let path = clip_pin::temp_png_path("babry-pin-export");
    export::save_new(
        &path,
        image,
        RectPx::new(0, 0, image.width(), image.height()),
        &[],
        fonts,
        png::Compression::Fast,
    )
}

fn copy_image(path: &Path) -> Result<(), String> {
    crate::clipboard::copy_png(path)
}

/// 弹出系统保存对话框（zenity 或 kdialog）后保存图片；取消时返回 `None`。
pub fn save_as(path: &Path) -> Result<Option<PathBuf>, String> {
    let default_format = config::resolve_save_format().unwrap_or_default();
    let default_path = path.with_extension(default_format.ext());
    let default = default_path.to_string_lossy().into_owned();
    let dialogs: [(&str, Vec<String>); 2] = [
        (
            "zenity",
            vec![
                "--file-selection".into(),
                "--save".into(),
                "--confirm-overwrite".into(),
                "--title=另存为".into(),
                format!("--filename={default}"),
            ],
        ),
        (
            "kdialog",
            vec![
                "--getsavefilename".into(),
                default.clone(),
                default_format.mime().into(),
            ],
        ),
    ];
    for (program, args) in dialogs {
        let output = match Command::new(program)
            .args(&args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        {
            Ok(output) => output,
            Err(_) => continue,
        };
        // 两种对话框取消时都以非零状态退出。
        if !output.status.success() {
            return Ok(None);
        }
        let chosen = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if chosen.is_empty() {
            return Ok(None);
        }
        let mut target = PathBuf::from(chosen);
        let mode = if target.extension().is_none() {
            target.set_extension(default_format.ext());
            export::SaveMode::Unique
        } else {
            export::SaveMode::Replace
        };
        let target_format = config::ImageFormat::from_path(&target).unwrap_or(default_format);
        if target != path {
            target = export::convert_image_file(path, &target, target_format, mode)?;
        }
        return Ok(Some(target));
    }
    Err("没有找到保存对话框，请安装 zenity 或 kdialog".into())
}

pub fn notify(message: &str) {
    eprintln!("babry: {message}");
    let _ = Command::new("notify-send")
        .args(["Babry", message])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn edges_at(position: (f64, f64), width: u32, height: u32) -> (bool, bool, bool, bool) {
    let (w, h) = (f64::from(width), f64::from(height));
    // 贴图很小时把边缘区域限制在三分之一以内，中间仍可拖动。
    let d = RESIZE_EDGE_DISTANCE.min(w / 3.0).min(h / 3.0);
    (
        position.0 <= d,
        position.1 <= d,
        position.0 >= w - d,
        position.1 >= h - d,
    )
}

fn cursor_for(edges: (bool, bool, bool, bool)) -> Shape {
    match edges {
        (true, true, _, _) => Shape::NwResize,
        (_, true, true, _) => Shape::NeResize,
        (_, _, true, true) => Shape::SeResize,
        (true, _, _, true) => Shape::SwResize,
        (true, _, _, _) => Shape::WResize,
        (_, true, _, _) => Shape::NResize,
        (_, _, true, _) => Shape::EResize,
        (_, _, _, true) => Shape::SResize,
        _ => Shape::Move,
    }
}

impl Pin {
    /// 在贴图坐标 `at` 处打开右键菜单，超出屏幕时向内收。
    fn open_menu(&mut self, at: (f64, f64), qh: &QueueHandle<Self>) {
        self.menu = None;
        let margin = self.hud.shadow_margin();
        let (w, h) = self.hud.context_menu_size(MENU_ITEMS.len());
        let size = (
            (w + margin * 2.0) as u32,
            (h + margin * 2.0) as u32,
        );
        let x = (f64::from(self.x) + at.0 - f64::from(margin)).round() as i32;
        let y = (f64::from(self.y) + at.1 - f64::from(margin)).round() as i32;
        let x = x.clamp(0, self.screen.0.saturating_sub(size.0) as i32);
        let y = y.clamp(0, self.screen.1.saturating_sub(size.1) as i32);
        let surface = self.compositor.create_surface(qh);
        let viewport = self._viewporter.get_viewport(&surface, qh, ());
        viewport.set_destination(size.0 as i32, size.1 as i32);
        let layer = self.shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("babry-pin-menu"),
            Some(&self._output.output),
        );
        // 与贴图相同的排他区设置，边距才在同一坐标系中（避开顶栏等面板）。
        layer.set_anchor(Anchor::TOP | Anchor::LEFT);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(size.0, size.1);
        layer.set_margin(y, 0, 0, x);
        layer.commit();
        let Ok(pool) = SlotPool::new(64 * 1024, &self.shm) else {
            return;
        };
        self.menu = Some(ContextMenu {
            layer,
            viewport,
            pool,
            buffer: None,
            size,
            hover: None,
            configured: false,
        });
    }

    fn draw_menu(&mut self) {
        let scale = self.scale;
        let Some(menu) = self.menu.as_mut() else {
            return;
        };
        if !menu.configured {
            return;
        }
        let physical = (
            (menu.size.0 as f32 * scale).ceil() as u32,
            (menu.size.1 as f32 * scale).ceil() as u32,
        );
        let Ok((buffer, canvas)) = menu.pool.create_buffer(
            physical.0 as i32,
            physical.1 as i32,
            physical.0 as i32 * 4,
            wl_shm::Format::Argb8888,
        ) else {
            return;
        };
        canvas.fill(0);
        let margin = self.hud.shadow_margin();
        let drawn = self.hud.draw_context_menu(
            canvas,
            physical,
            tiny_skia::Transform::from_scale(
                physical.0 as f32 / menu.size.0 as f32,
                physical.1 as f32 / menu.size.1 as f32,
            ),
            (margin, margin),
            &MENU_ITEMS,
            menu.hover,
            Some(MENU_ITEMS.len() - 1),
            &mut self.fonts,
            self.dark,
        );
        if drawn.is_err() {
            return;
        }
        for pixel in canvas.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        let surface = menu.layer.wl_surface();
        if buffer.attach_to(surface).is_err() {
            return;
        }
        surface.damage_buffer(0, 0, physical.0 as i32, physical.1 as i32);
        menu.viewport
            .set_destination(menu.size.0 as i32, menu.size.1 as i32);
        surface.commit();
        // 旧缓冲区在新内容提交后释放。
        menu.buffer = Some(buffer);
    }

    fn sync_border(&mut self) {
        let w = self.width as i32;
        let h = self.height as i32;
        let buf = self.border_buffer.wl_buffer();
        let rects = [
            (0, 0, w, 1),
            (0, h - 1, w, 1),
            (0, 1, 1, (h - 2).max(0)),
            (w - 1, 1, 1, (h - 2).max(0)),
        ];
        for (strip, rect) in self.border_strips.iter_mut().zip(rects) {
            strip.show(buf, rect);
        }
    }

    fn export_effective_path(&mut self) -> Result<(PathBuf, bool), String> {
        if self.turns == 0 {
            return Ok((self.path.clone(), false));
        }
        let temp = write_shm_temp_png(&self.image, &mut self.fonts)?;
        Ok((temp, true))
    }

    fn trigger_copy(&mut self) {
        match self.export_effective_path() {
            Ok((path, remove_after)) => {
                std::thread::spawn(move || {
                    if let Err(error) = copy_image(&path) {
                        notify(&error);
                    }
                    if remove_after {
                        let _ = std::fs::remove_file(&path);
                    }
                });
            }
            Err(error) => notify(&error),
        }
    }

    fn trigger_quick_save(&mut self) {
        match self.export_effective_path() {
            Ok((path, remove_after)) => {
                std::thread::spawn(move || {
                    match save_to_default_dir(&path) {
                        Ok(saved) => notify(&format!("已保存贴图: {}", saved.display())),
                        Err(error) => notify(&error),
                    }
                    if remove_after {
                        let _ = std::fs::remove_file(&path);
                    }
                });
            }
            Err(error) => notify(&error),
        }
    }

    fn trigger_save_as(&mut self) {
        match self.export_effective_path() {
            Ok((path, remove_after)) => {
                std::thread::spawn(move || {
                    match save_as(&path) {
                        Ok(Some(target)) => eprintln!("已另存为: {}", target.display()),
                        Ok(None) => {}
                        Err(error) => notify(&error),
                    }
                    if remove_after {
                        let _ = std::fs::remove_file(&path);
                    }
                });
            }
            Err(error) => notify(&error),
        }
    }

    fn trigger_edit(&mut self) {
        let output = self.output_name.clone();
        if self.turns == 0 {
            if let Some(temp_path) = self.cleanup_path.take() {
                if let Err(error) = spawn_edit(&temp_path, Some(output.as_str()), true) {
                    self.cleanup_path = Some(temp_path);
                    notify(&error);
                    return;
                }
            } else if let Err(error) = spawn_edit(&self.path, Some(output.as_str()), false) {
                notify(&error);
                return;
            }
            self.exit = true;
            return;
        }
        match write_shm_temp_png(&self.image, &mut self.fonts) {
            Ok(rotated_path) => {
                if let Err(error) = spawn_edit(&rotated_path, Some(output.as_str()), true) {
                    let _ = std::fs::remove_file(&rotated_path);
                    notify(&error);
                    return;
                }
                if let Some(old_temp) = self.cleanup_path.take() {
                    let _ = std::fs::remove_file(old_temp);
                }
                self.exit = true;
            }
            Err(error) => notify(&error),
        }
    }

    fn menu_action(&mut self, index: usize) {
        self.menu = None;
        match index {
            0 => self.trigger_copy(),
            1 => self.trigger_save_as(),
            2 => self.trigger_edit(),
            _ => self.exit = true,
        }
    }

    fn apply_geometry(&mut self, x: i32, y: i32, width: u32, height: u32) {
        let width = width.clamp(1, self.screen.0.max(1));
        let height = height.clamp(1, self.screen.1.max(1));
        let x = x.clamp(0, self.screen.0.saturating_sub(width) as i32);
        let y = y.clamp(0, self.screen.1.saturating_sub(height) as i32);
        if (x, y, width, height) == (self.x, self.y, self.width, self.height) {
            return;
        }
        let resized = (width, height) != (self.width, self.height);
        if resized {
            self.viewport.set_destination(width as i32, height as i32);
            self.layer.set_size(width, height);
        }
        self.x = x;
        self.y = y;
        self.width = width;
        self.height = height;
        if resized {
            self.sync_border();
        }
        self.layer.set_margin(y, 0, 0, x);
        self.layer.commit();
    }

    fn rotate(&mut self, delta: u8) {
        let delta = delta % 4;
        if delta == 0 {
            return;
        }
        self.menu = None;
        self.last_click = None;
        self.image.orient(u32::from(delta), false);
        self.turns = (self.turns + delta) % 4;
        if delta % 2 == 1 {
            self.base = (self.base.1, self.base.0);
        }
        let format = if self.image.has_alpha() {
            wl_shm::Format::Argb8888
        } else {
            wl_shm::Format::Xrgb8888
        };
        let next_buffer = self.pool.create_buffer(
            0,
            self.image.width() as i32,
            self.image.height() as i32,
            self.image.stride() as i32,
            format,
            &self.qh,
            (),
        );
        self.buffer = next_buffer;
        let surface = self.layer.wl_surface();
        surface.attach(Some(&self.buffer), 0, 0);
        surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        let (target_w, target_h) = if delta % 2 == 1 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        };
        let fit = (f64::from(self.screen.0) / f64::from(target_w))
            .min(f64::from(self.screen.1) / f64::from(target_h))
            .min(1.0);
        let next_w = ((f64::from(target_w) * fit).round() as u32).max(1);
        let next_h = ((f64::from(target_h) * fit).round() as u32).max(1);
        let cx = self.x + self.width as i32 / 2;
        let cy = self.y + self.height as i32 / 2;
        let next_x = (cx - next_w as i32 / 2).clamp(0, self.screen.0.saturating_sub(next_w) as i32);
        let next_y = (cy - next_h as i32 / 2).clamp(0, self.screen.1.saturating_sub(next_h) as i32);
        self.x = next_x;
        self.y = next_y;
        self.width = next_w;
        self.height = next_h;
        self.viewport.set_destination(next_w as i32, next_h as i32);
        self.layer.set_size(next_w, next_h);
        self.layer.set_margin(next_y, 0, 0, next_x);
        self.sync_border();
        self.layer.commit();
    }

    fn reset_zoom(&mut self) {
        let cx = self.x + self.width as i32 / 2;
        let cy = self.y + self.height as i32 / 2;
        self.apply_geometry(
            cx - self.base.0 as i32 / 2,
            cy - self.base.1 as i32 / 2,
            self.base.0,
            self.base.1,
        );
    }

    fn motion(&mut self, position: (f64, f64)) {
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        if !drag.moved
            && (position.0 - drag.grab.0)
                .abs()
                .max((position.1 - drag.grab.1).abs())
                >= 3.0
        {
            drag.moved = true;
        }
        let drag = *drag;
        let (px, py, pw, ph) = drag.geometry;
        let origin = match self.coordinates {
            PointerCoordinates::Grab => (px, py),
            PointerCoordinates::Surface => (self.x, self.y),
        };
        // 从按下时的几何计算总位移，反向拖动不会累计误差。
        let dx = f64::from(origin.0) + position.0 - f64::from(px) - drag.grab.0;
        let dy = f64::from(origin.1) + position.1 - f64::from(py) - drag.grab.1;
        let (left_edge, top_edge, right_edge, bottom_edge) = drag.edges;
        if !(left_edge || top_edge || right_edge || bottom_edge) {
            self.apply_geometry(
                (f64::from(px) + dx).round() as i32,
                (f64::from(py) + dy).round() as i32,
                pw,
                ph,
            );
            return;
        }
        let (mut left, mut top) = (f64::from(px), f64::from(py));
        let (mut right, mut bottom) = (left + f64::from(pw), top + f64::from(ph));
        if left_edge {
            left = (left + dx).min(right - MIN_PIN_SIZE);
        }
        if right_edge {
            right = (right + dx).max(left + MIN_PIN_SIZE);
        }
        if top_edge {
            top = (top + dy).min(bottom - MIN_PIN_SIZE);
        }
        if bottom_edge {
            bottom = (bottom + dy).max(top + MIN_PIN_SIZE);
        }
        self.apply_geometry(
            left.round() as i32,
            top.round() as i32,
            (right - left).round() as u32,
            (bottom - top).round() as u32,
        );
    }

    /// 滚轮以贴图中心为锚点、基于当前尺寸等比缩放（保留手动拉伸的比例）。
    fn zoom_by(&mut self, factor: f64) {
        let max = (f64::from(self.screen.0) / f64::from(self.width))
            .min(f64::from(self.screen.1) / f64::from(self.height));
        let min = (f64::from(self.base.0) * 0.2 / f64::from(self.width))
            .max(MIN_PIN_SIZE / f64::from(self.width.min(self.height)));
        let factor = factor.clamp(min.min(1.0), max.max(1.0));
        let width = (f64::from(self.width) * factor).round().max(1.0) as u32;
        let height = (f64::from(self.height) * factor).round().max(1.0) as u32;
        let cx = self.x + self.width as i32 / 2;
        let cy = self.y + self.height as i32 / 2;
        self.apply_geometry(cx - width as i32 / 2, cy - height as i32 / 2, width, height);
    }

    fn update_cursor(&mut self, position: (f64, f64)) {
        let shape = match self.drag {
            Some(drag) if drag.edges == (false, false, false, false) => Shape::Grabbing,
            Some(drag) => cursor_for(drag.edges),
            None => cursor_for(edges_at(position, self.width, self.height)),
        };
        if self.cursor_shape != Some(shape)
            && let Some(device) = &self.cursor_device
        {
            device.set_shape(self.cursor_serial, shape);
            self.cursor_shape = Some(shape);
        }
    }
}

impl CompositorHandler for Pin {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for Pin {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl SeatHandler for Pin {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            if let (Some(manager), Some(pointer)) = (&self.cursor_manager, &self.pointer) {
                self.cursor_device = Some(manager.get_shape_device(pointer, qh));
            }
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            self.pointer = None;
            self.cursor_device = None;
        }
        if capability == Capability::Keyboard {
            self.keyboard = None;
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinShortcut {
    Close,
    Copy,
    QuickSave,
    SaveAs,
    Edit,
    RotateCw,
    RotateCcw,
    ZoomIn,
    ZoomOut,
    ResetZoom,
}

/// 贴图快捷键映射（Wayland 与 X11 共用）。
pub fn shortcut_for(keysym: Keysym, ctrl: bool, shift: bool) -> Option<PinShortcut> {
    match keysym {
        Keysym::Escape | Keysym::q | Keysym::Q => Some(PinShortcut::Close),
        Keysym::c | Keysym::C => Some(PinShortcut::Copy),
        Keysym::s | Keysym::S => {
            if shift {
                Some(PinShortcut::SaveAs)
            } else {
                let _ = ctrl;
                Some(PinShortcut::QuickSave)
            }
        }
        Keysym::e | Keysym::E | Keysym::Return | Keysym::KP_Enter => Some(PinShortcut::Edit),
        Keysym::a | Keysym::A | Keysym::Left => Some(PinShortcut::RotateCcw),
        Keysym::d | Keysym::D | Keysym::r | Keysym::R | Keysym::Right => {
            Some(PinShortcut::RotateCw)
        }
        Keysym::plus | Keysym::equal | Keysym::KP_Add => Some(PinShortcut::ZoomIn),
        Keysym::minus | Keysym::KP_Subtract => Some(PinShortcut::ZoomOut),
        Keysym::_0 | Keysym::KP_0 => Some(PinShortcut::ResetZoom),
        _ => None,
    }
}

impl KeyboardHandler for Pin {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }
    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
    }
    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        if event.keysym == Keysym::Escape && self.menu.take().is_some() {
            return;
        }
        match shortcut_for(event.keysym, self.ctrl, self.shift) {
            Some(PinShortcut::Close) => self.exit = true,
            Some(PinShortcut::Copy) => self.trigger_copy(),
            Some(PinShortcut::QuickSave) => self.trigger_quick_save(),
            Some(PinShortcut::SaveAs) => self.trigger_save_as(),
            Some(PinShortcut::Edit) => self.trigger_edit(),
            Some(PinShortcut::RotateCw) => self.rotate(1),
            Some(PinShortcut::RotateCcw) => self.rotate(3),
            Some(PinShortcut::ZoomIn) => self.zoom_by(1.1),
            Some(PinShortcut::ZoomOut) => self.zoom_by(1.0 / 1.1),
            Some(PinShortcut::ResetZoom) => self.reset_zoom(),
            None => {}
        }
    }
    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }
    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.ctrl = modifiers.ctrl;
        self.shift = modifiers.shift;
    }
}

impl PointerHandler for Pin {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        // 同一帧内只应用最后一次移动；松开前先应用它，避免丢失最后一段位移。
        let mut last_motion = None;
        for event in events {
            if let Some(menu) = self.menu.as_mut()
                && event.surface == *menu.layer.wl_surface()
            {
                let margin = self.hud.shadow_margin();
                let hit = self.hud.context_hit(
                    MENU_ITEMS.len(),
                    (
                        event.position.0 - f64::from(margin),
                        event.position.1 - f64::from(margin),
                    ),
                );
                if std::env::var_os("BABRY_TRACE").is_some() {
                    eprintln!(
                        "babry: 贴图菜单 {:?} {:?} -> {hit:?}",
                        event.kind, event.position
                    );
                }
                match event.kind {
                    PointerEventKind::Enter { serial } => {
                        if let Some(device) = &self.cursor_device {
                            device.set_shape(serial, Shape::Default);
                        }
                        self.cursor_shape = None;
                    }
                    // 指针移出菜单即关闭，避免悬浮菜单无法收起。
                    PointerEventKind::Leave { .. } => {
                        self.menu = None;
                        continue;
                    }
                    PointerEventKind::Press { button: LEFT, .. } => {
                        if let Some(index) = hit {
                            self.menu_action(index);
                        }
                        continue;
                    }
                    PointerEventKind::Press { button: RIGHT, .. } => {
                        self.menu = None;
                        continue;
                    }
                    _ => {}
                }
                if let Some(menu) = self.menu.as_mut()
                    && menu.hover != hit
                {
                    menu.hover = hit;
                    self.draw_menu();
                }
                continue;
            }
            if event.surface != *self.layer.wl_surface() {
                continue;
            }
            match event.kind {
                PointerEventKind::Enter { serial } => {
                    self.cursor_serial = serial;
                    self.cursor_shape = None;
                }
                PointerEventKind::Press { button: LEFT, .. } => {
                    self.menu = None;
                    self.drag = Some(Drag {
                        grab: event.position,
                        geometry: (self.x, self.y, self.width, self.height),
                        edges: edges_at(event.position, self.width, self.height),
                        moved: false,
                    });
                }
                PointerEventKind::Release { button: LEFT, .. } => {
                    if let Some(position) = last_motion.take() {
                        self.motion(position);
                    }
                    if let Some(drag) = self.drag.take()
                        && !drag.moved
                        && drag.edges == (false, false, false, false)
                    {
                        let now = Instant::now();
                        if let Some((prev_time, prev_pos)) = self.last_click
                            && now.duration_since(prev_time)
                                <= Duration::from_millis(DOUBLE_CLICK_MS)
                            && (event.position.0 - prev_pos.0).hypot(event.position.1 - prev_pos.1)
                                <= 6.0
                        {
                            self.last_click = None;
                            self.exit = true;
                        } else {
                            self.last_click = Some((now, event.position));
                        }
                    } else {
                        self.last_click = None;
                    }
                }
                // 右键打开菜单；关闭贴图改为菜单项或双击/Esc，避免误触。
                PointerEventKind::Press { button: RIGHT, .. } => {
                    self.drag = None;
                    self.last_click = None;
                    self.open_menu(event.position, qh);
                }
                PointerEventKind::Motion { .. } => last_motion = Some(event.position),
                PointerEventKind::Axis { vertical, .. } => {
                    let steps = if vertical.value120 != 0 {
                        f64::from(vertical.value120) / 120.0
                    } else if vertical.discrete != 0 {
                        f64::from(vertical.discrete)
                    } else {
                        vertical.absolute / 15.0
                    };
                    if steps != 0.0 {
                        self.zoom_by(0.9_f64.powf(steps));
                    }
                }
                _ => {}
            }
            self.update_cursor(event.position);
        }
        if let Some(position) = last_motion {
            self.motion(position);
        }
    }
}

impl LayerShellHandler for Pin {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if self.menu.as_ref().is_some_and(|menu| menu.layer == *layer) {
            self.menu = None;
        } else {
            self.exit = true;
        }
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        _: LayerSurfaceConfigure,
        _: u32,
    ) {
        if let Some(menu) = self.menu.as_mut()
            && menu.layer == *layer
        {
            menu.configured = true;
            self.draw_menu();
            return;
        }
        if !self.configured {
            // 贴图内容只提交一次（旋转时替换缓冲）；后续拉伸由视口完成。
            let surface = self.layer.wl_surface();
            surface.attach(Some(&self.buffer), 0, 0);
            surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
            self.sync_border();
            self.layer.commit();
            self.configured = true;
        }
    }
}

impl ShmHandler for Pin {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_compositor!(Pin);
delegate_subcompositor!(Pin);
delegate_output!(Pin);
delegate_shm!(Pin);
delegate_noop!(Pin: ignore wp_viewporter::WpViewporter);
delegate_noop!(Pin: ignore wp_viewport::WpViewport);
delegate_noop!(Pin: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Pin: ignore WlBuffer);
delegate_seat!(Pin);
delegate_keyboard!(Pin);
delegate_pointer!(Pin);
delegate_layer!(Pin);
delegate_registry!(Pin);
impl ProvidesRegistryState for Pin {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_detection_keeps_a_draggable_center_on_small_pins() {
        assert_eq!(edges_at((2.0, 2.0), 200, 100), (true, true, false, false));
        assert_eq!(
            edges_at((100.0, 50.0), 200, 100),
            (false, false, false, false)
        );
        assert_eq!(
            edges_at((199.0, 50.0), 200, 100),
            (false, false, true, false)
        );
        // 30 像素宽的贴图：边缘区域缩到 10 像素，中心仍可移动。
        assert_eq!(edges_at((15.0, 15.0), 30, 30), (false, false, false, false));
    }

    #[test]
    fn pin_shortcuts_map_cleanly() {
        assert_eq!(
            shortcut_for(Keysym::Escape, false, false),
            Some(PinShortcut::Close)
        );
        assert_eq!(
            shortcut_for(Keysym::q, false, false),
            Some(PinShortcut::Close)
        );
        assert_eq!(
            shortcut_for(Keysym::c, true, false),
            Some(PinShortcut::Copy)
        );
        assert_eq!(
            shortcut_for(Keysym::s, false, false),
            Some(PinShortcut::QuickSave)
        );
        assert_eq!(
            shortcut_for(Keysym::S, false, true),
            Some(PinShortcut::SaveAs)
        );
        assert_eq!(
            shortcut_for(Keysym::e, false, false),
            Some(PinShortcut::Edit)
        );
        assert_eq!(
            shortcut_for(Keysym::d, false, false),
            Some(PinShortcut::RotateCw)
        );
        assert_eq!(
            shortcut_for(Keysym::a, false, false),
            Some(PinShortcut::RotateCcw)
        );
        assert_eq!(
            shortcut_for(Keysym::_0, false, false),
            Some(PinShortcut::ResetZoom)
        );
    }
}
