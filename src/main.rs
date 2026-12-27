//! Babry native Wayland editor.
//!
//! The GUI path is an SCTK layer-shell surface backed by wl_shm. The daemon is
//! only a Unix-socket launcher: it does not initialize Wayland while idle.

use babry::{
    cli, compositor, config, daemon, kde, native_pin, presentation, screencopy, smart_select,
};
use std::os::unix::process::CommandExt;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Instant,
};

#[path = "core/budget.rs"]
mod budget;
#[path = "platform/editor.rs"]
mod editor;
#[path = "features/longshot.rs"]
mod longshot;
#[path = "ui_host/scene.rs"]
mod scene;
#[path = "platform/x11_editor.rs"]
mod x11_editor;
#[path = "platform/x11_pin.rs"]
mod x11_pin;

/// glibc 2.43 把 `acosf` 的默认符号版本提升到了 2.43；自己实现可避免发布二进制
/// 只能运行在最新发行版。用 atan2 而不是 `f64::acos`，防止 LTO 把它折回 `acosf`。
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

/// 同上：glibc 2.43 也提升了 `atan2f` 的默认符号版本。用 `f64::atan2`（glibc 2.2.5 的
/// `atan2`）计算后再取单精度。
#[cfg(target_env = "gnu")]
#[unsafe(no_mangle)]
extern "C" fn atan2f(y: f32, x: f32) -> f32 {
    f64::from(y).atan2(f64::from(x)) as f32
}

/// GUI 是可替换的外挂工作台程序；按 `[gui].theme` 解析后 exec，避免闲置 CLI 父进程。
fn open_gui(settings: bool) -> Result<(), String> {
    let theme_id = config::resolve_theme_id().unwrap_or_else(|e| {
        eprintln!("babry: 读取主题配置失败 ({e})，回退到默认主题");
        babry::theme::DEFAULT_THEME_ID.into()
    });
    let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let path = babry::theme::resolve_console_exe(&theme_id)?;
    let mut command = Command::new(&path);
    if settings {
        command.arg("--settings");
    }
    command
        .env("BABRY_EXE", &current_exe)
        .env("BABRY_THEME_ID", &theme_id);
    if babry::clipboard::x11_session() {
        command.env_remove("WAYLAND_DISPLAY");
    }
    Err(format!(
        "无法打开工作台 {}: {}（请一并构建并安装控制台外挂或 babry-gui）",
        path.display(),
        command.exec()
    ))
}

fn list_themes_json() -> Result<(), String> {
    let items: Vec<_> = babry::theme::list_themes()
        .iter()
        .map(babry::theme::ThemeInfo::to_json_value)
        .collect();
    let out = serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?;
    println!("{out}");
    Ok(())
}

fn main() {
    let command = match cli::parse(std::env::args()) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("babry: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = budget::enter(&command) {
        eprintln!("babry: {error}");
        std::process::exit(1);
    }
    if matches!(command, cli::Command::Region | cli::Command::Screen)
        && std::env::var_os("BABRY_PANEL_HANDOFF").is_some()
    {
        // exec 已关闭工作台连接；等待合成器结束退场动画再截图。
        presentation::settle();
    }
    // 高频快捷键在编辑器关闭时只返回退出状态，避免刷屏通知。
    let quiet = matches!(command, cli::Command::Nudge(_));
    if let Err(error) = dispatch(command) {
        if quiet {
            eprintln!("babry: {error}");
            std::process::exit(1);
        }
        let _ = Command::new("notify-send")
            .args(["--app-name", "babry", "Babry", &error])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            // 通知服务可能不可用；错误返回不能等待通知的 D-Bus 调用。
            .spawn();
        eprintln!("babry: {error}");
        std::process::exit(1);
    }
}

fn dispatch(command: cli::Command) -> Result<(), String> {
    match command {
        cli::Command::Version => {
            println!("babry {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        cli::Command::Help => {
            println!("{}", cli::usage());
            Ok(())
        }
        cli::Command::Gui => open_gui(false),
        cli::Command::Settings => open_gui(true),
        cli::Command::Nudge(nudge) => babry::nudge::send(nudge),
        cli::Command::ListOutputs => list_outputs(),
        cli::Command::ListThemes => list_themes_json(),
        cli::Command::Daemon => run_daemon(),
        cli::Command::DaemonStatus => daemon_status(),
        cli::Command::StopDaemon => stop_daemon(),
        cli::Command::InstallDesktop => install_desktop(),
        cli::Command::Pin(path) => native_pin(&path, None),
        cli::Command::PinSurface(path) => native_pin(&path, None),
        cli::Command::PinClipboard => pin_clipboard(None),
        cli::Command::Edit(path) => edit_image_session(&path, None, None, false),
        cli::Command::EditTemp(path) => edit_image_session(&path, None, None, true),
        cli::Command::Region => capture_or_forward(false, None, None),
        cli::Command::Screen => capture_or_forward(true, None, None),
        cli::Command::OnOutput { command, name } => match *command {
            cli::Command::Region => capture_or_forward(false, Some(name), None),
            cli::Command::Screen => capture_or_forward(true, Some(name), None),
            cli::Command::Pin(path) => native_pin(&path, Some(name)),
            cli::Command::PinSurface(path) => native_pin(&path, Some(name)),
            cli::Command::PinClipboard => pin_clipboard(Some(name)),
            cli::Command::Edit(path) => edit_image_session(&path, Some(name), None, false),
            cli::Command::EditTemp(path) => edit_image_session(&path, Some(name), None, true),
            _ => Err("--output 组合无效".into()),
        },
        cli::Command::Standalone(command) => dispatch_standalone(*command, None),
        cli::Command::WithSaveDir { command, directory } => {
            dispatch_wrapped(*command, Some(directory))
        }
        cli::Command::DebugSelection { source, directory } => debug_selection(&source, &directory),
        cli::Command::X11Clipboard(path) => babry::x11::serve_clipboard(&path),
        cli::Command::X11ClipboardText(path) => babry::x11::serve_clipboard_text(&path),
    }
}

fn dispatch_wrapped(command: cli::Command, save_dir: Option<PathBuf>) -> Result<(), String> {
    match command {
        cli::Command::Standalone(command) => dispatch_standalone(*command, save_dir),
        cli::Command::Region => capture_or_forward(false, None, save_dir),
        cli::Command::Screen => capture_or_forward(true, None, save_dir),
        cli::Command::Edit(path) => edit_image_session(&path, None, save_dir, false),
        cli::Command::EditTemp(path) => edit_image_session(&path, None, save_dir, true),
        cli::Command::OnOutput { command, name } => match *command {
            cli::Command::Region => capture_or_forward(false, Some(name), save_dir),
            cli::Command::Screen => capture_or_forward(true, Some(name), save_dir),
            cli::Command::Edit(path) => edit_image_session(&path, Some(name), save_dir, false),
            cli::Command::EditTemp(path) => edit_image_session(&path, Some(name), save_dir, true),
            _ => Err("--save-dir 组合无效".into()),
        },
        _ => Err("--save-dir 仅用于截图或编辑图片".into()),
    }
}

fn dispatch_standalone(command: cli::Command, save_dir: Option<PathBuf>) -> Result<(), String> {
    let _lease = presentation::editor_lease()?;
    match command {
        cli::Command::Region => capture_session(false, None, save_dir),
        cli::Command::Screen => capture_session(true, None, save_dir),
        cli::Command::OnOutput { command, name } => match *command {
            cli::Command::Region => capture_session(false, Some(name), save_dir),
            cli::Command::Screen => capture_session(true, Some(name), save_dir),
            _ => Err("--standalone 仅用于截图".into()),
        },
        _ => Err("--standalone 仅用于截图".into()),
    }
}

fn capture_or_forward(
    direct_edit: bool,
    output: Option<String>,
    save_dir: Option<PathBuf>,
) -> Result<(), String> {
    let directory = config::resolve_save_dir(save_dir.as_deref())?;
    let _lease = presentation::editor_lease()?;
    let request = daemon::Request::Capture {
        direct_edit,
        output: output.clone(),
        save_dir: directory.clone(),
    };
    if let Some(reply) = daemon::send(&request)? {
        return reply.ok.then_some(()).ok_or(reply.message);
    }
    capture_session(direct_edit, output, Some(directory))
}

fn capture_session(
    direct_edit: bool,
    output: Option<String>,
    save_dir: Option<PathBuf>,
) -> Result<(), String> {
    // standalone 和转发失败的本地路径均已持有编辑器共享锁。
    let started = Instant::now();
    let trace = std::env::var_os("BABRY_TRACE").is_some();
    let x11 = babry::clipboard::x11_session();
    let (selected, source) = if x11 {
        let selected = compositor::select_output(&compositor::outputs()?, output.as_deref())?;
        let image = x11_capture(&selected)?;
        (selected, image)
    } else {
        match screencopy::capture_selected(output.as_deref()) {
            Ok(result) => result,
            Err(_) if compositor::Backend::detect().ok() == Some(compositor::Backend::Kde) => {
                let selected =
                    compositor::select_output(&compositor::outputs()?, output.as_deref())?;
                let image = kde::capture(&selected.name)?;
                (selected, image)
            }
            Err(error) => return Err(error),
        }
    };
    if trace {
        eprintln!(
            "babry: 截图完成 {}x{} {:.1}ms",
            source.width(),
            source.height(),
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    let directory = config::resolve_save_dir(save_dir.as_deref())?;
    let (settings, niri_config) = config::EditorSettings::load(true)?;
    babry::ocr_worker::launch(&settings.ocr);
    if settings.ocr.is_available() {
        babry::translate_worker::launch(&settings.translate);
    }
    let full = babry::core::RectPx::new(0, 0, source.width(), source.height());
    let source = Arc::new(source);
    let (candidates, selection) = if direct_edit {
        (None, full)
    } else {
        // X11 下没有合成器窗口信息，只用 CV 分析。
        let seeds = if x11 {
            Vec::new()
        } else {
            compositor::window_seeds_with_config(
                &selected,
                (source.width(), source.height()),
                &niri_config,
            )
        };
        // 智能选区分析与 Wayland 初始化并行；首帧先显示合成器给出的焦点窗口。
        let selection = seeds.first().map(|seed| seed.preferred).unwrap_or(full);
        let image = source.clone();
        let pending = smart_select::Pending::spawn(seeds, move |seeds| {
            let started = Instant::now();
            let candidates = smart_select::detect_windows(&image, seeds);
            if trace {
                eprintln!(
                    "babry: 智能选区 {} 个候选 {:.1}ms",
                    candidates.len(),
                    started.elapsed().as_secs_f64() * 1000.0
                );
            }
            candidates
        })?;
        (Some(pending), selection)
    };
    launch_editor(EditorLaunch {
        source,
        selected,
        selection,
        direct_edit,
        canvas: false,
        save_dir: directory,
        candidates,
        settings,
        x11,
    })
}

struct EditorLaunch {
    source: Arc<babry::shm_image::ShmImage>,
    selected: compositor::OutputInfo,
    selection: babry::core::RectPx,
    direct_edit: bool,
    canvas: bool,
    save_dir: PathBuf,
    candidates: Option<smart_select::Pending>,
    settings: config::EditorSettings,
    x11: bool,
}

fn launch_editor(launch: EditorLaunch) -> Result<(), String> {
    if launch.x11 {
        return x11_editor::run(x11_editor::Session {
            source: launch.source,
            output: launch.selected,
            selection: launch.selection,
            direct_edit: launch.direct_edit,
            canvas: launch.canvas,
            save_dir: launch.save_dir,
            candidates: launch.candidates,
            settings: launch.settings,
        });
    }
    editor::NativeEditor::run(editor::Session {
        source: launch.source,
        direct_edit: launch.direct_edit,
        canvas: launch.canvas,
        save_dir: launch.save_dir,
        output: Some(launch.selected.name.clone()),
        logical: (launch.selected.width, launch.selected.height),
        selection: launch.selection,
        candidates: launch.candidates,
        output_info: Some(launch.selected),
        settings: launch.settings,
    })
}

fn edit_image_session(
    path: &Path,
    output: Option<String>,
    save_dir: Option<PathBuf>,
    delete_source: bool,
) -> Result<(), String> {
    let _lease = presentation::editor_lease()?;
    let source = Arc::new(babry::clip_pin::load_image(path)?);
    if delete_source {
        let _ = std::fs::remove_file(path);
    }
    let outputs = compositor::outputs()?;
    let selected = compositor::select_output(&outputs, output.as_deref())?;
    let directory = config::resolve_save_dir(save_dir.as_deref())?;
    let (settings, _) = config::EditorSettings::load(false)?;
    babry::ocr_worker::launch(&settings.ocr);
    if settings.ocr.is_available() {
        babry::translate_worker::launch(&settings.translate);
    }
    let selection = babry::core::RectPx::new(0, 0, source.width(), source.height());
    launch_editor(EditorLaunch {
        source,
        selected,
        selection,
        direct_edit: true,
        canvas: true,
        save_dir: directory,
        candidates: None,
        settings,
        x11: babry::clipboard::x11_session(),
    })
}

/// 离线诊断：输出候选框 JSON 和叠加图，便于在真实截图上评估智能选区。
fn debug_selection(source: &Path, directory: &Path) -> Result<(), String> {
    let image = babry::shm_image::ShmImage::read_png(source)?;
    let niri_config = config::resolve_niri_config()?;
    // 调试时如果当前桌面尺寸和图片一致，就用真实窗口几何，复现正式路径。
    let seeds = compositor::outputs()
        .ok()
        .and_then(|outputs| compositor::select_output(&outputs, None).ok())
        .filter(|output| {
            let expected = (f64::from(output.width) * f64::from(output.scale)).round() as u32;
            expected.abs_diff(image.width()) <= 2
                && (f64::from(output.height) * f64::from(output.scale)).round() as u32
                    == image.height()
        })
        .map(|output| {
            compositor::window_seeds_with_config(
                &output,
                (image.width(), image.height()),
                &niri_config,
            )
        })
        .unwrap_or_default();
    if std::env::var_os("BABRY_TRACE_SELECTION").is_some() {
        eprintln!("窗口种子: {seeds:?}");
    }
    let started = Instant::now();
    let candidates = smart_select::detect_windows(&image, &seeds);
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let list: Vec<_> = candidates
        .iter()
        .map(|c| {
            serde_json::json!({
                "x": c.rect.x, "y": c.rect.y, "width": c.rect.width, "height": c.rect.height,
                "quality": c.quality, "seed": c.seed, "primary": c.primary, "layer": c.layer,
            })
        })
        .collect();
    let report = serde_json::json!({
        "width": image.width(), "height": image.height(),
        "elapsed_ms": elapsed, "candidates": list,
    });
    std::fs::write(
        directory.join("candidates.json"),
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let mut pixmap = tiny_skia::Pixmap::new(image.width(), image.height()).ok_or("图像尺寸无效")?;
    let row = image.width() as usize * 4;
    for (y, line) in pixmap.data_mut().chunks_exact_mut(row).enumerate() {
        image.read_row(0, y as i32, line);
    }
    for c in &candidates {
        let mut paint = tiny_skia::Paint::default();
        let good = c.quality >= 0.72;
        paint.set_color_rgba8(
            if good { 40 } else { 255 },
            if good { 220 } else { 80 },
            60,
            200,
        );
        if let Some(rect) = tiny_skia::Rect::from_xywh(
            c.rect.x as f32 + 0.5,
            c.rect.y as f32 + 0.5,
            c.rect.width as f32 - 1.0,
            c.rect.height as f32 - 1.0,
        ) {
            let path = tiny_skia::PathBuilder::from_rect(rect);
            let stroke = tiny_skia::Stroke {
                width: 1.0,
                ..Default::default()
            };
            pixmap.stroke_path(
                &path,
                &paint,
                &stroke,
                tiny_skia::Transform::identity(),
                None,
            );
        }
    }
    let file =
        std::fs::File::create(directory.join("candidates.png")).map_err(|e| e.to_string())?;
    let mut encoder =
        png::Encoder::new(std::io::BufWriter::new(file), image.width(), image.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(pixmap.data()))
        .map_err(|e| e.to_string())?;
    println!(
        "{} 个候选（{} 个窗口种子），{elapsed:.1}ms",
        candidates.len(),
        seeds.len()
    );
    Ok(())
}

fn list_outputs() -> Result<(), String> {
    for output in compositor::outputs()? {
        println!(
            "{}: {}x{} at ({}, {}) scale {}{}",
            output.name,
            output.width,
            output.height,
            output.x,
            output.y,
            output.scale,
            if output.focused { " [focused]" } else { "" }
        );
    }
    Ok(())
}

fn native_pin(path: &Path, output: Option<String>) -> Result<(), String> {
    run_pin(
        babry::clip_pin::PreparedPin {
            path: path.to_owned(),
            image: babry::clip_pin::load_image(path)?,
            delete_on_exit: false,
        },
        output,
    )
}

fn run_pin(pin: babry::clip_pin::PreparedPin, output: Option<String>) -> Result<(), String> {
    let run = if babry::clipboard::x11_session() {
        x11_pin::run_prepared
    } else {
        native_pin::run_prepared
    };
    run(&pin.path, output, pin.delete_on_exit, pin.image)
}

fn pin_clipboard(output: Option<String>) -> Result<(), String> {
    let outputs = compositor::outputs()?;
    let selected = compositor::select_output(&outputs, output.as_deref())?;
    let prepared =
        babry::clip_pin::prepare_clipboard_pin((selected.width, selected.height), selected.scale)?;
    run_pin(prepared, Some(selected.name))
}

/// X11：截取所选显示器在根窗口中的范围。
fn x11_capture(output: &compositor::OutputInfo) -> Result<babry::shm_image::ShmImage, String> {
    use x11rb::connection::Connection;
    let (conn, screen) = babry::x11::connect()?;
    let root = conn.setup().roots[screen].root;
    babry::x11::capture(
        &conn,
        root,
        babry::core::RectPx::new(output.x, output.y, output.width, output.height),
    )
}

fn daemon_status() -> Result<(), String> {
    match daemon::send(&daemon::Request::Status)? {
        Some(reply) if reply.ok => {
            println!("{}", reply.message);
            Ok(())
        }
        Some(reply) => Err(reply.message),
        None => {
            println!("后台未运行");
            Ok(())
        }
    }
}

fn stop_daemon() -> Result<(), String> {
    match daemon::send(&daemon::Request::Stop)? {
        Some(reply) if reply.ok => {
            println!("{}", reply.message);
            Ok(())
        }
        Some(reply) => Err(reply.message),
        None => {
            println!("后台未运行");
            Ok(())
        }
    }
}

fn install_desktop() -> Result<(), String> {
    let path = babry::desktop::install_force()?;
    println!("已生成桌面快捷方式: {}", path.display());
    Ok(())
}

fn run_daemon() -> Result<(), String> {
    let _ = babry::desktop::ensure_installed();
    let server = daemon::Server::bind()?;
    let ocr_cfg = config::resolve_ocr_config().ok();
    let ocr_available = ocr_cfg.as_ref().is_some_and(config::OcrConfig::is_available);
    let ocr_startup = ocr_cfg
        .as_ref()
        .and_then(babry::ocr_worker::launch_daemon);
    let translate_startup = ocr_available
        .then(|| config::resolve_translate_config().ok())
        .flatten()
        .and_then(|config| babry::translate_worker::launch_daemon(&config));
    let busy = Arc::new(AtomicBool::new(false));
    let current = std::env::current_exe().map_err(|error| error.to_string())?;
    let tray = babry::tray::spawn(current.clone());
    let worker_busy = busy.clone();
    let result = server.run(|request| match request {
        daemon::Request::Status => daemon::Reply::ok(if busy.load(Ordering::Acquire) {
            "后台运行中：正在处理截图"
        } else {
            "后台运行中：空闲"
        }),
        daemon::Request::Stop => daemon::Reply::ok("后台正在退出"),
        daemon::Request::Capture {
            direct_edit,
            output,
            save_dir,
        } => {
            if busy
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return daemon::Reply::error("后台正在处理上一张截图，请先保存或取消");
            }
            if let Some(tray) = &tray {
                tray.set_busy(true);
            }
            let mut command = vec!["--standalone".to_string()];
            if direct_edit {
                command.push("--screen".into());
            }
            if let Some(output) = output {
                command.extend(["--output".into(), output]);
            }
            command.extend(["--save-dir".into(), save_dir.to_string_lossy().into_owned()]);
            let busy = worker_busy.clone();
            let tray_worker = tray.clone();
            match Command::new(&current)
                .args(command)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
            {
                Ok(mut child) => {
                    thread::spawn(move || {
                        let _ = child.wait();
                        busy.store(false, Ordering::Release);
                        if let Some(tray) = tray_worker {
                            tray.set_busy(false);
                        }
                    });
                    daemon::Reply::ok("截图请求已接收")
                }
                Err(error) => {
                    worker_busy.store(false, Ordering::Release);
                    if let Some(tray) = &tray {
                        tray.set_busy(false);
                    }
                    daemon::Reply::error(format!("无法启动截图会话: {error}"))
                }
            }
        }
    });
    if let Some(tray) = tray {
        tray.shutdown();
    }
    if let Some(startup) = ocr_startup {
        let _ = startup.join();
    }
    if let Some(startup) = translate_startup {
        let _ = startup.join();
    }
    if let Ok(config) = config::resolve_ocr_config()
        && let Some(worker) = babry::ocr_worker::Worker::enabled(&config)
        && let Err(e) = worker.stop_managed()
    {
        eprintln!("Babry OCR: {e}");
    }
    if let Ok(config) = config::resolve_translate_config()
        && let Some(worker) = babry::translate_worker::Worker::enabled(&config)
        && let Err(e) = worker.stop_managed()
    {
        eprintln!("Babry 翻译: {e}");
    }
    result
}

#[cfg(test)]
mod tests {
    #[cfg(target_env = "gnu")]
    #[test]
    fn acosf_compat_wrapper_matches_double_precision_reference() {
        for x in [-1.0_f32, -0.75, -0.25, -0.0, 0.25, 0.5, 0.999, 1.0] {
            // f64::acos 走 libm 的 acos，不会被本文件的 acosf 覆盖。
            let reference = f64::from(x).acos() as f32;
            assert!(
                (super::acosf(x) - reference).abs() < 1e-6,
                "acosf({x}) = {} != {reference}",
                super::acosf(x)
            );
        }
        assert!(super::acosf(1.5).is_nan());
        for (y, x) in [(1.0_f32, 1.0_f32), (-2.0, 0.5), (0.0, -1.0), (3.0, 0.0)] {
            let reference = f64::from(y).atan2(f64::from(x)) as f32;
            assert!((super::atan2f(y, x) - reference).abs() < 1e-6);
        }
        assert!(super::acosf(-1.5).is_nan());
    }
}
