//! Babry 截图工作台：GPUI 只在前台存在；关闭最后一个窗口即退出进程。
mod artwork;
mod bubble;
mod design;
mod icons;
mod installer;
mod profiles;
mod settings;
mod translate_installer;
mod translate_profiles;
mod view;
use babry::presentation;
use gpui::{App, Application, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};
use smol::{Timer, future, net::unix::UnixListener, prelude::*};
use std::{
    cell::RefCell, ffi::OsString, io, os::unix::process::CommandExt, process::Command, rc::Rc,
    time::Duration,
};
use view::{Center, Page};

/// 保留系统字体/DPI，只缩小高 DPI 下工作台的初始视口。设置内容本身可滚动。
/// 像素缓冲随物理面积而非逻辑面积增长。
fn initial_size(cx: &App) -> gpui::Size<gpui::Pixels> {
    let display = cx.primary_display().map(|d| d.bounds().size);
    let scale = if babry::clipboard::x11_session() {
        display.and_then(|d| {
            babry::x11::root_width()
                .ok()
                .map(|w| w as f32 / f32::from(d.width).max(1.))
        })
    } else {
        babry::compositor::outputs()
            .ok()
            .and_then(|outputs| babry::compositor::select_output(&outputs, None).ok())
            .map(|o| o.scale)
    }
    .unwrap_or(1.)
    .max(1.);
    let factor = (1.45 / scale).min(1.);
    let preferred = size(px((730. * factor).max(520.)), px((486. * factor).max(350.)));
    display.map_or(preferred, |screen| preferred.min(&screen))
}

/// 同 `src/main.rs`：避免 glibc 2.43 的 `acosf`/`asinf`/`atan2f` 符号版本限制。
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
extern "C" fn asinf(x: f32) -> f32 {
    if x.abs() > 1.0 {
        return f32::NAN;
    }
    let x = f64::from(x);
    let root = (1.0 - x * x).max(0.0).sqrt();
    x.atan2(root) as f32
}

#[cfg(target_env = "gnu")]
#[unsafe(no_mangle)]
extern "C" fn atan2f(y: f32, x: f32) -> f32 {
    f64::from(y).atan2(f64::from(x)) as f32
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Babry 工作台: {error}");
        let _ = Command::new("notify-send")
            .args(["--app-name=Babry", "Babry 工作台", &error])
            .spawn();
        std::process::exit(1);
    }
}
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let settings = match args.as_slice() {
        [] => false,
        [s] if s == "--settings" || s == "--setting" => true,
        _ => return Err("用法：babry-gui [--settings]".into()),
    };
    if gpui::guess_compositor() == "Headless" {
        return Err("找不到 Wayland 或 X11 显示会话".into());
    }
    let _ = babry::desktop::ensure_installed();
    let native = resolve_babry_exe()?;
    let Some((_lease, listener)) = presentation::open_panel(settings)? else {
        return Ok(());
    };
    translate_installer::sync_installed_scripts();
    if let Ok(ocr) = babry::config::resolve_ocr_config() {
        babry::ocr_worker::launch(&ocr);
        if ocr.is_available()
            && let Ok(tr) = babry::config::resolve_translate_config()
        {
            babry::translate_worker::launch(&tr);
        }
    }
    let theme_id = std::env::var("BABRY_THEME_ID")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| babry::config::resolve_theme_id().ok())
        .unwrap_or_else(|| "default".into());
    design::set_sharp(cfg!(feature = "snipaste") || theme_id == "snipaste");
    let render_pixels = babry::config::resolve_render_pixels().unwrap_or_default();
    gpui::set_wayland_software_pixel_limit(render_pixels.manual_option());
    let listener = UnixListener::try_from(listener).map_err(|e| e.to_string())?;
    let launch = Rc::new(RefCell::new(None::<Vec<OsString>>));
    let error = Rc::new(RefCell::new(None));
    Application::new().with_assets(icons::Assets).run({
        let launch = launch.clone();
        let error = error.clone();
        move |cx: &mut App| {
            view::bindings(cx);
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            let window = cx.open_window(
                WindowOptions {
                    app_id: Some("io.github.kregonia.Babry".into()),
                    titlebar: Some(TitlebarOptions {
                        title: Some(
                            if design::is_sharp() {
                                "Babry · Snipaste 经典"
                            } else {
                                "Babry"
                            }
                            .into(),
                        ),
                        ..Default::default()
                    }),
                    window_bounds: Some(WindowBounds::centered(initial_size(cx), cx)),
                    window_min_size: Some(size(px(520.), px(350.))),
                    is_minimizable: false,
                    ..Default::default()
                },
                |window, cx| {
                    let entity = cx.new(|cx| {
                        Center::new(
                            if settings { Page::General } else { Page::Home },
                            launch,
                            window,
                            cx,
                        )
                    });
                    window.on_window_should_close(cx, {
                        let entity = entity.downgrade();
                        move |_, cx| entity.update(cx, |s, cx| s.can_leave(cx)).unwrap_or(true)
                    });
                    entity
                },
            );
            let window = match window {
                Ok(w) => w,
                Err(e) => {
                    error.replace(Some(format!("无法创建工作台窗口：{e}")));
                    cx.quit();
                    return;
                }
            };
            cx.activate(true);
            // 等待 socket 可读，不为收消息安排空闲轮询；读写都限为一个字节。
            cx.spawn(async move |cx| {
                while let Ok((mut stream, _)) = listener.accept().await {
                    let mut op = [0];
                    let read = future::or(stream.read_exact(&mut op), async {
                        Timer::after(Duration::from_secs(2)).await;
                        Err(io::ErrorKind::TimedOut.into())
                    })
                    .await;
                    if read.is_err() {
                        continue;
                    }
                    let accepted = window
                        .update(cx, |s, w, cx| match op[0] {
                            presentation::YIELD => s.can_leave(cx),
                            presentation::HOME | presentation::SETTINGS => {
                                s.switch(
                                    if op[0] == presentation::HOME {
                                        Page::Home
                                    } else {
                                        Page::General
                                    },
                                    cx,
                                );
                                w.activate_window();
                                true
                            }
                            _ => false,
                        })
                        .unwrap_or(false);
                    let _ = stream.write_all(if accepted { b"+" } else { b"-" }).await;
                    if accepted && op[0] == presentation::YIELD {
                        let _ = cx.update(|cx| cx.quit());
                        break;
                    }
                }
            })
            .detach();
        }
    });
    if let Some(e) = error.take() {
        return Err(e);
    }
    if let Some(args) = launch.take() {
        // exec 释放整套工作台缓冲和字体缓存，不让它们与截图进程叠加。
        let e = Command::new(native)
            .args(args)
            .env("BABRY_PANEL_HANDOFF", "1")
            .exec();
        return Err(format!("无法启动 Babry 主程序：{e}"));
    }
    Ok(())
}

fn resolve_babry_exe() -> Result<std::path::PathBuf, String> {
    if let Some(path) = std::env::var_os("BABRY_EXE")
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        && path.is_file()
    {
        return Ok(path);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    for candidate in [
        exe.with_file_name("babry"),
        exe.parent()
            .and_then(std::path::Path::parent)
            .and_then(std::path::Path::parent)
            .map(|p| p.join("babry"))
            .unwrap_or_default(),
        exe.parent()
            .and_then(std::path::Path::parent)
            .and_then(std::path::Path::parent)
            .map(|p| p.join("bin/babry"))
            .unwrap_or_default(),
    ] {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    let sibling = exe.with_file_name("babry");
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("babry");
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err(format!(
        "请将 babry 和 babry-gui 放在同一目录，或通过 BABRY_EXE 指定主程序：{}",
        sibling.display()
    ))
}
