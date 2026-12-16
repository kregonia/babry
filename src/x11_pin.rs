//! X11 贴图：带 1px 细边框的无窗口装饰置顶窗口。支持拖动、滚轮或按键缩放、
//! 90° 旋转、快捷键操作、双击关闭、右键菜单（复制、另存为、编辑、关闭）。
use crate::x11_editor::{Surface, create_window};
use babry::{
    compositor::{self, OutputInfo},
    core::RectPx,
    font::Fonts,
    hud::LoadedHud,
    native_pin::{
        MENU_ITEMS, PinShortcut, notify, save_as, save_to_default_dir, shortcut_for, spawn_edit,
        write_shm_temp_png,
    },
    shm_image::ShmImage,
    x11,
};
use std::{
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tiny_skia::{FilterQuality, Paint, Pixmap, PixmapPaint, Rect, Transform};
use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        xproto::{self, ConnectionExt as _, EventMask},
    },
};

const DOUBLE_CLICK_MS: u64 = 350;

#[derive(Clone, Copy)]
enum ExportKind {
    Copy,
    QuickSave,
    SaveAs,
}

fn events() -> EventMask {
    EventMask::KEY_PRESS
        | EventMask::BUTTON_PRESS
        | EventMask::BUTTON_RELEASE
        | EventMask::POINTER_MOTION
        | EventMask::LEAVE_WINDOW
        | EventMask::EXPOSURE
}

fn pixmap_from_shm(image: &ShmImage) -> Result<Pixmap, String> {
    let mut pixmap = Pixmap::new(image.width(), image.height()).ok_or("贴图尺寸无效")?;
    let row = image.width() as usize * 4;
    for (y, line) in pixmap.data_mut().chunks_exact_mut(row).enumerate() {
        image.read_row(0, y as i32, line);
    }
    Ok(pixmap)
}

fn spawn_export_action(
    turns: u8,
    path: &Path,
    image: &ShmImage,
    fonts: &mut Fonts,
    kind: ExportKind,
) {
    let temp = (turns != 0)
        .then(|| write_shm_temp_png(image, fonts))
        .transpose();
    match temp {
        Ok(opt) => {
            let target = opt.clone().unwrap_or_else(|| path.to_path_buf());
            std::thread::spawn(move || {
                match kind {
                    ExportKind::Copy => {
                        if let Err(error) = babry::clipboard::copy_png(&target) {
                            notify(&error);
                        }
                    }
                    ExportKind::QuickSave => match save_to_default_dir(&target) {
                        Ok(saved) => notify(&format!("已保存贴图: {}", saved.display())),
                        Err(error) => notify(&error),
                    },
                    ExportKind::SaveAs => match save_as(&target) {
                        Ok(Some(saved)) => eprintln!("已另存为: {}", saved.display()),
                        Ok(None) => {}
                        Err(error) => notify(&error),
                    },
                }
                if opt.is_some() {
                    let _ = std::fs::remove_file(&target);
                }
            });
        }
        Err(error) => notify(&error),
    }
}

fn launch_reedit(
    turns: u8,
    path: &Path,
    image: &ShmImage,
    fonts: &mut Fonts,
    cleanup_path: &mut Option<PathBuf>,
    output_name: &str,
) -> bool {
    let launch = if turns == 0 {
        if let Some(tmp) = cleanup_path.take() {
            let res = spawn_edit(&tmp, Some(output_name), true);
            if res.is_err() {
                *cleanup_path = Some(tmp);
            }
            res
        } else {
            spawn_edit(path, Some(output_name), false)
        }
    } else {
        write_shm_temp_png(image, fonts).and_then(|rot| {
            let res = spawn_edit(&rot, Some(output_name), true);
            if res.is_err() {
                let _ = std::fs::remove_file(&rot);
            } else if let Some(old_tmp) = cleanup_path.take() {
                let _ = std::fs::remove_file(old_tmp);
            }
            res
        })
    };
    match launch {
        Ok(()) => true,
        Err(error) => {
            notify(&error);
            false
        }
    }
}

struct Menu {
    rect: RectPx,
    surface: Surface,
    hover: Option<usize>,
}

struct PinDrag {
    start: (i16, i16),
    origin: (i32, i32),
    moved: bool,
}

pub fn run_prepared(
    path: &Path,
    output: Option<String>,
    cleanup_on_exit: bool,
    mut image: ShmImage,
) -> Result<(), String> {
    let mut pixmap = pixmap_from_shm(&image)?;
    let outputs = compositor::outputs()?;
    let output: OutputInfo = compositor::select_output(&outputs, output.as_deref())?;
    let (conn, screen_index) = x11::connect()?;
    let screen = conn.setup().roots[screen_index].clone();
    let keymap = x11::Keymap::load(&conn)?;

    // 1:1 显示，超出显示器时等比缩小，居中。
    let fit = (f64::from(output.width) / f64::from(pixmap.width()))
        .min(f64::from(output.height) / f64::from(pixmap.height()))
        .min(1.0);
    let mut base = (
        ((f64::from(pixmap.width()) * fit).round() as u32).max(1),
        ((f64::from(pixmap.height()) * fit).round() as u32).max(1),
    );
    let mut size = base;
    let mut origin = (
        output.x + (output.width.saturating_sub(size.0) / 2) as i32,
        output.y + (output.height.saturating_sub(size.1) / 2) as i32,
    );
    let window = create_window(
        &conn,
        &screen,
        RectPx::new(origin.0, origin.1, size.0, size.1),
        events(),
    )?;
    conn.map_window(window).map_err(|e| e.to_string())?;
    let mut surface = Surface::new(&conn, window, size)?;
    let mut fonts = Fonts::from_system_config();
    let hud = LoadedHud::from_system_config();
    let dark = babry::config::resolve_appearance()
        .map(|a| a.is_dark())
        .unwrap_or(true);
    let mut menu: Option<Menu> = None;
    let mut drag: Option<PinDrag> = None;
    let mut last_click: Option<(Instant, (i16, i16))> = None;
    let mut turns: u8 = 0;
    let mut cleanup_path: Option<PathBuf> = cleanup_on_exit.then(|| path.to_path_buf());
    let mut dirty = true;
    let fd = conn.stream().as_raw_fd();

    let close_menu = |menu: &mut Option<Menu>| {
        if let Some(m) = menu.take() {
            let w = m.surface.window;
            m.surface.destroy(&conn);
            let _ = conn.destroy_window(w);
            true
        } else {
            false
        }
    };

    let result: Result<(), String> = 'outer: loop {
        while let Some(event) = conn.poll_for_event().map_err(|e| e.to_string())? {
            let in_menu = |w: xproto::Window, menu: &Option<Menu>| {
                menu.as_ref().is_some_and(|m| m.surface.window == w)
            };
            match event {
                Event::Expose(_) => dirty = true,
                Event::KeyPress(key) => {
                    let ctrl = u16::from(key.state) & u16::from(xproto::KeyButMask::CONTROL) != 0;
                    let shift = u16::from(key.state) & u16::from(xproto::KeyButMask::SHIFT) != 0;
                    let (keysym, _) = keymap.lookup(key.detail, key.state.into());
                    if keysym == smithay_client_toolkit::seat::keyboard::Keysym::Escape
                        && close_menu(&mut menu)
                    {
                        continue;
                    }
                    let action = shortcut_for(keysym, ctrl, shift);
                    match action {
                        Some(PinShortcut::Close) => break 'outer Ok(()),
                        Some(PinShortcut::Copy) => {
                            spawn_export_action(turns, path, &image, &mut fonts, ExportKind::Copy);
                        }
                        Some(PinShortcut::QuickSave) => {
                            spawn_export_action(
                                turns,
                                path,
                                &image,
                                &mut fonts,
                                ExportKind::QuickSave,
                            );
                        }
                        Some(PinShortcut::SaveAs) => {
                            spawn_export_action(
                                turns,
                                path,
                                &image,
                                &mut fonts,
                                ExportKind::SaveAs,
                            );
                        }
                        Some(PinShortcut::Edit) => {
                            close_menu(&mut menu);
                            if launch_reedit(
                                turns,
                                path,
                                &image,
                                &mut fonts,
                                &mut cleanup_path,
                                &output.name,
                            ) {
                                break 'outer Ok(());
                            }
                        }
                        Some(PinShortcut::RotateCw | PinShortcut::RotateCcw) => {
                            let delta = if action == Some(PinShortcut::RotateCw) {
                                1
                            } else {
                                3
                            };
                            close_menu(&mut menu);
                            last_click = None;
                            image.orient(u32::from(delta), false);
                            turns = (turns + delta) % 4;
                            base = (base.1, base.0);
                            pixmap = pixmap_from_shm(&image)?;
                            let (tw, th) = (size.1, size.0);
                            let fit = (f64::from(output.width) / f64::from(tw))
                                .min(f64::from(output.height) / f64::from(th))
                                .min(1.0);
                            let next = (
                                ((f64::from(tw) * fit).round() as u32).max(1),
                                ((f64::from(th) * fit).round() as u32).max(1),
                            );
                            let center =
                                (origin.0 + size.0 as i32 / 2, origin.1 + size.1 as i32 / 2);
                            size = next;
                            origin = (
                                (center.0 - size.0 as i32 / 2).clamp(
                                    output.x,
                                    output.x + output.width.saturating_sub(size.0) as i32,
                                ),
                                (center.1 - size.1 as i32 / 2).clamp(
                                    output.y,
                                    output.y + output.height.saturating_sub(size.1) as i32,
                                ),
                            );
                            conn.configure_window(
                                window,
                                &xproto::ConfigureWindowAux::new()
                                    .x(origin.0)
                                    .y(origin.1)
                                    .width(size.0)
                                    .height(size.1),
                            )
                            .map_err(|e| e.to_string())?;
                            let old =
                                std::mem::replace(&mut surface, Surface::new(&conn, window, size)?);
                            old.destroy(&conn);
                            dirty = true;
                        }
                        Some(
                            PinShortcut::ZoomIn | PinShortcut::ZoomOut | PinShortcut::ResetZoom,
                        ) => {
                            let next = match action {
                                Some(PinShortcut::ZoomIn) => (
                                    ((f64::from(size.0) * 1.1).round() as u32)
                                        .clamp(32, output.width),
                                    ((f64::from(size.1) * 1.1).round() as u32)
                                        .clamp(32, output.height),
                                ),
                                Some(PinShortcut::ZoomOut) => (
                                    ((f64::from(size.0) / 1.1).round() as u32)
                                        .clamp(32, output.width),
                                    ((f64::from(size.1) / 1.1).round() as u32)
                                        .clamp(32, output.height),
                                ),
                                _ => base,
                            };
                            let center =
                                (origin.0 + size.0 as i32 / 2, origin.1 + size.1 as i32 / 2);
                            size = next;
                            origin = (
                                (center.0 - size.0 as i32 / 2).clamp(
                                    output.x,
                                    output.x + output.width.saturating_sub(size.0) as i32,
                                ),
                                (center.1 - size.1 as i32 / 2).clamp(
                                    output.y,
                                    output.y + output.height.saturating_sub(size.1) as i32,
                                ),
                            );
                            conn.configure_window(
                                window,
                                &xproto::ConfigureWindowAux::new()
                                    .x(origin.0)
                                    .y(origin.1)
                                    .width(size.0)
                                    .height(size.1),
                            )
                            .map_err(|e| e.to_string())?;
                            let old =
                                std::mem::replace(&mut surface, Surface::new(&conn, window, size)?);
                            old.destroy(&conn);
                            dirty = true;
                        }
                        None => {}
                    }
                }
                Event::ButtonPress(b) if in_menu(b.event, &menu) => {
                    let index = hud.context_hit(
                        MENU_ITEMS.len(),
                        (f64::from(b.event_x), f64::from(b.event_y)),
                    );
                    close_menu(&mut menu);
                    match index {
                        Some(0) => {
                            spawn_export_action(turns, path, &image, &mut fonts, ExportKind::Copy);
                        }
                        Some(1) => {
                            spawn_export_action(
                                turns,
                                path,
                                &image,
                                &mut fonts,
                                ExportKind::SaveAs,
                            );
                        }
                        Some(2) => {
                            if launch_reedit(
                                turns,
                                path,
                                &image,
                                &mut fonts,
                                &mut cleanup_path,
                                &output.name,
                            ) {
                                break 'outer Ok(());
                            }
                        }
                        Some(_) => break 'outer Ok(()),
                        None => {}
                    }
                }
                Event::MotionNotify(m) if in_menu(m.event, &menu) => {
                    if let Some(open) = menu.as_mut() {
                        let hover = hud.context_hit(
                            MENU_ITEMS.len(),
                            (f64::from(m.event_x), f64::from(m.event_y)),
                        );
                        if hover != open.hover {
                            open.hover = hover;
                            draw_menu(&conn, open, &hud, &mut fonts, dark)?;
                        }
                    }
                }
                // 只处理真正的移出；抓取开始/结束产生的 Leave 不算。
                Event::LeaveNotify(l)
                    if in_menu(l.event, &menu) && l.mode == xproto::NotifyMode::NORMAL =>
                {
                    close_menu(&mut menu);
                }
                Event::ButtonPress(b) => match b.detail {
                    1 => {
                        close_menu(&mut menu);
                        let _ = conn.set_input_focus(
                            xproto::InputFocus::PARENT,
                            window,
                            x11rb::CURRENT_TIME,
                        );
                        drag = Some(PinDrag {
                            start: (b.root_x, b.root_y),
                            origin,
                            moved: false,
                        });
                    }
                    3 => {
                        // 右键打开菜单，避免一次误触就关闭贴图。
                        close_menu(&mut menu);
                        let (w, h) = hud.context_menu_size(MENU_ITEMS.len());
                        let rect = RectPx::new(
                            i32::from(b.root_x).min(output.x + output.width as i32 - w as i32),
                            i32::from(b.root_y).min(output.y + output.height as i32 - h as i32),
                            w as u32,
                            h as u32,
                        );
                        let menu_window = create_window(&conn, &screen, rect, events())?;
                        conn.map_window(menu_window).map_err(|e| e.to_string())?;
                        let mut open = Menu {
                            rect,
                            surface: Surface::new(&conn, menu_window, (rect.width, rect.height))?,
                            hover: None,
                        };
                        draw_menu(&conn, &mut open, &hud, &mut fonts, dark)?;
                        menu = Some(open);
                    }
                    4 | 5 => {
                        let factor = if b.detail == 4 { 1.1 } else { 1.0 / 1.1 };
                        let next = (
                            ((f64::from(size.0) * factor).round() as u32).clamp(32, output.width),
                            ((f64::from(size.1) * factor).round() as u32).clamp(32, output.height),
                        );
                        let center = (origin.0 + size.0 as i32 / 2, origin.1 + size.1 as i32 / 2);
                        size = next;
                        origin = (center.0 - size.0 as i32 / 2, center.1 - size.1 as i32 / 2);
                        conn.configure_window(
                            window,
                            &xproto::ConfigureWindowAux::new()
                                .x(origin.0)
                                .y(origin.1)
                                .width(size.0)
                                .height(size.1),
                        )
                        .map_err(|e| e.to_string())?;
                        let old =
                            std::mem::replace(&mut surface, Surface::new(&conn, window, size)?);
                        old.destroy(&conn);
                        dirty = true;
                    }
                    _ => {}
                },
                Event::MotionNotify(m) => {
                    if let Some(active) = drag.as_mut() {
                        if !active.moved
                            && (m.root_x - active.start.0)
                                .abs()
                                .max((m.root_y - active.start.1).abs())
                                >= 3
                        {
                            active.moved = true;
                        }
                        origin = (
                            active.origin.0 + i32::from(m.root_x - active.start.0),
                            active.origin.1 + i32::from(m.root_y - active.start.1),
                        );
                        conn.configure_window(
                            window,
                            &xproto::ConfigureWindowAux::new().x(origin.0).y(origin.1),
                        )
                        .map_err(|e| e.to_string())?;
                    }
                }
                Event::ButtonRelease(b) if b.detail == 1 => {
                    if let Some(finished) = drag.take()
                        && !finished.moved
                    {
                        let now = Instant::now();
                        let pos = (b.root_x, b.root_y);
                        if let Some((prev_t, prev_p)) = last_click
                            && now.duration_since(prev_t) <= Duration::from_millis(DOUBLE_CLICK_MS)
                            && (pos.0 - prev_p.0).abs().max((pos.1 - prev_p.1).abs()) <= 6
                        {
                            break 'outer Ok(());
                        } else {
                            last_click = Some((now, pos));
                        }
                    } else {
                        last_click = None;
                    }
                }
                _ => {}
            }
        }
        if dirty {
            let bytes = surface.image.bytes_mut();
            bytes.fill(0);
            let mut target =
                tiny_skia::PixmapMut::from_bytes(bytes, size.0, size.1).ok_or("贴图尺寸无效")?;
            target.draw_pixmap(
                0,
                0,
                pixmap.as_ref(),
                &PixmapPaint {
                    quality: FilterQuality::Bilinear,
                    ..PixmapPaint::default()
                },
                Transform::from_scale(
                    size.0 as f32 / image.width() as f32,
                    size.1 as f32 / image.height() as f32,
                ),
                None,
            );
            draw_pin_border(&mut target, size.0, size.1);
            surface.present(&conn)?;
            dirty = false;
        }
        conn.flush().map_err(|e| e.to_string())?;
        let mut pollfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: pollfd 指向栈上的有效对象。
        unsafe { libc::poll(&mut pollfd, 1, 200) };
    };

    close_menu(&mut menu);
    surface.destroy(&conn);
    let _ = conn.destroy_window(window);
    if let Some(temp) = cleanup_path {
        let _ = std::fs::remove_file(temp);
    }
    result
}

fn draw_pin_border(target: &mut tiny_skia::PixmapMut<'_>, width: u32, height: u32) {
    let mut paint = Paint::default();
    paint.set_color_rgba8(120, 126, 136, 245);
    let w = width as f32;
    let h = height as f32;
    for rect in [
        Rect::from_xywh(0.0, 0.0, w, 1.0),
        Rect::from_xywh(0.0, (h - 1.0).max(0.0), w, 1.0),
        Rect::from_xywh(0.0, 1.0, 1.0, (h - 2.0).max(0.0)),
        Rect::from_xywh((w - 1.0).max(0.0), 1.0, 1.0, (h - 2.0).max(0.0)),
    ]
    .into_iter()
    .flatten()
    {
        target.fill_rect(rect, &paint, Transform::identity(), None);
    }
}

fn draw_menu(
    conn: &x11rb::rust_connection::RustConnection,
    menu: &mut Menu,
    hud: &LoadedHud,
    fonts: &mut Fonts,
    dark: bool,
) -> Result<(), String> {
    let size = (menu.rect.width, menu.rect.height);
    let bytes = menu.surface.image.bytes_mut();
    // 没有透明窗口：先铺面板底色，圆角外也是同色。
    let bg = if dark {
        [24, 31, 44, 255]
    } else {
        [244, 248, 254, 255]
    };
    for pixel in bytes.chunks_exact_mut(4) {
        pixel.copy_from_slice(&bg);
    }
    hud.draw_context_menu(
        bytes,
        size,
        Transform::identity(),
        (0.0, 0.0),
        &MENU_ITEMS,
        menu.hover,
        Some(MENU_ITEMS.len() - 1),
        fonts,
        dark,
    )?;
    menu.surface.present(conn)
}
