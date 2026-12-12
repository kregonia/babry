//! 滚动长截图的取帧与拼接。编辑器保持打开：工具栏和选区边框留在截图区域之外，
//! 选区内的输入穿透到下方窗口；后台线程按区域连续截图交给 `stitch` 拼接，
//! 再次点击长截图按钮后拼接结果成为可编辑的长图画布。
use babry::{
    compositor::{Backend, OutputInfo},
    core::RectPx,
    kde,
    screencopy::Grabber,
    shm_image::ShmImage,
    stitch::{Frame, MAX_HEIGHT, Preview, Push, Stitcher},
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// 滚动期间缩短间隔以保留更多重叠，停下后恢复低频取帧。
const IDLE_INTERVAL: Duration = Duration::from_millis(80);
const ACTIVE_INTERVAL: Duration = Duration::from_millis(33);
const ACTIVE_WINDOW: Duration = Duration::from_millis(300);
const GAP_DELAY: Duration = Duration::from_millis(400);
/// 等待编辑器表面从屏幕上消失后再取第一帧。
const SETTLE: Duration = Duration::from_millis(250);

/// 后台线程报告给控制条的进度。
#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub height: u32,
    pub push: Push,
    gap: bool,
}

/// 以取帧时间为准，不受界面刷新频率、合成器延迟或一次取走多帧的影响。
#[derive(Default)]
struct Gap {
    since: Option<Instant>,
    samples: u32,
}

impl Gap {
    fn update(&mut self, push: Push, now: Instant) -> bool {
        if push != Push::Lost {
            *self = Self::default();
            return false;
        }
        self.samples = self.samples.saturating_add(1);
        let start = *self.since.get_or_insert(now);
        self.samples >= 3 && now.duration_since(start) >= GAP_DELAY
    }
}

/// 把物理像素选区换算为输出逻辑坐标，向内取整，保证边框落在截图区域之外。
pub fn logical_region(selection: RectPx, physical: (u32, u32), logical: (u32, u32)) -> RectPx {
    let sx = f64::from(logical.0) / f64::from(physical.0.max(1));
    let sy = f64::from(logical.1) / f64::from(physical.1.max(1));
    let left = (f64::from(selection.x) * sx).ceil() as i32;
    let top = (f64::from(selection.y) * sy).ceil() as i32;
    let right = ((f64::from(selection.x) + f64::from(selection.width)) * sx).floor() as i32;
    let bottom = ((f64::from(selection.y) + f64::from(selection.height)) * sy).floor() as i32;
    let left = left.clamp(0, logical.0 as i32);
    let top = top.clamp(0, logical.1 as i32);
    RectPx::new(
        left,
        top,
        (right.min(logical.0 as i32) - left).max(1) as u32,
        (bottom.min(logical.1 as i32) - top).max(1) as u32,
    )
}

/// 取帧来源：wlroots screencopy 直接截区域；KDE 截整屏再裁剪。
enum Source {
    Wlr(Box<Grabber>),
    Kde {
        name: String,
        crop: RectPx,
    },
    /// X11 没有合成器缓冲区可截，直接读根窗口的对应区域（编辑器窗口此时已隐藏）。
    X11 {
        conn: Box<x11rb::rust_connection::RustConnection>,
        root: u32,
        rect: RectPx,
    },
}

impl Source {
    fn open(output: &OutputInfo, region: RectPx) -> Result<Self, String> {
        if babry::clipboard::x11_session() {
            let (conn, screen) = babry::x11::connect()?;
            let root = x11rb::connection::Connection::setup(&conn).roots[screen].root;
            let rect = RectPx::new(
                output.x + region.x,
                output.y + region.y,
                region.width,
                region.height,
            );
            return Ok(Self::X11 {
                conn: Box::new(conn),
                root,
                rect,
            });
        }
        let area = (
            region.x,
            region.y,
            region.width as i32,
            region.height as i32,
        );
        match Grabber::new(Some(&output.name), Some(area)) {
            Ok(grabber) => Ok(Self::Wlr(Box::new(grabber))),
            // KWin 没有 wlr-screencopy，改用 ScreenShot2 截整屏后裁剪。
            Err(_) if Backend::detect().ok() == Some(Backend::Kde) => {
                let scale = f64::from(output.scale);
                let crop = RectPx::new(
                    (f64::from(region.x) * scale).round() as i32,
                    (f64::from(region.y) * scale).round() as i32,
                    (f64::from(region.width) * scale).round() as u32,
                    (f64::from(region.height) * scale).round() as u32,
                );
                Ok(Self::Kde {
                    name: output.name.clone(),
                    crop,
                })
            }
            Err(error) => Err(error),
        }
    }

    fn frame(&mut self) -> Result<Frame, String> {
        match self {
            Self::Wlr(grabber) => {
                let image = grabber.grab()?;
                let full = RectPx::new(0, 0, image.width(), image.height());
                Ok(to_frame(&image, full))
            }
            Self::Kde { name, crop } => Ok(to_frame(&kde::capture(name)?, *crop)),
            Self::X11 { conn, root, rect } => {
                let image = babry::x11::capture(conn, *root, *rect)?;
                let full = RectPx::new(0, 0, image.width(), image.height());
                Ok(to_frame(&image, full))
            }
        }
    }
}

/// 把共享内存图像中的一块区域转换为紧密排列的 RGB 行。
fn to_frame(image: &ShmImage, rect: RectPx) -> Frame {
    let mut rgba = vec![0u8; rect.width as usize * 4];
    let mut rgb = Vec::with_capacity(rect.width as usize * rect.height as usize * 3);
    for y in 0..rect.height as i32 {
        image.read_row(rect.x, rect.y + y, &mut rgba);
        for pixel in rgba.chunks_exact(4) {
            rgb.extend_from_slice(&pixel[..3]);
        }
    }
    Frame {
        width: rect.width,
        height: rect.height,
        rgb,
    }
}

/// 将剩余字节换算成最终 BGRA 画布的行数。原截图和已打开的贴图已计入 memory.current。
fn height_limit(
    remaining: Option<u64>,
    physical: (u32, u32),
    selection: RectPx,
    x11: bool,
    kde: bool,
) -> Result<u32, String> {
    let Some(remaining) = remaining else {
        return Ok(MAX_HEIGHT);
    };
    let screen = u64::from(physical.0) * u64::from(physical.1);
    let area = u64::from(selection.width) * u64::from(selection.height);
    // Wayland 的两块透明缓冲尚未创建。X11 在此时已经分配了主窗口和底图。
    let surfaces = if x11 { 0 } else { screen * 8 };
    // 取帧峰值包括两帧 RGB、一次抓屏和可见标注层。KDE 先截整屏。
    let frames = area * 6 + if kde { screen * 4 } else { area * 4 };
    let reserve = surfaces + frames + 12 * 1024 * 1024;
    let stride = u64::from(selection.width.max(1)) * 4;
    let rows = (remaining.saturating_sub(reserve) / stride).min(u64::from(MAX_HEIGHT)) as u32;
    if rows <= selection.height {
        return Err("长截图剩余内存不足，请缩小选区或关闭部分贴图".into());
    }
    Ok(rows)
}

/// 后台取帧和拼接；`stop` 置位后返回拼接器。
fn spawn_worker(
    mut source: Source,
    stop: Arc<AtomicBool>,
    progress: Sender<Progress>,
    preview: Arc<Mutex<Option<Preview>>>,
    limit: u32,
) -> JoinHandle<Result<Stitcher, String>> {
    thread::spawn(move || {
        let trace = std::env::var_os("BABRY_TRACE").is_some();
        let mut stitcher = Stitcher::with_limit(limit);
        let mut gap = Gap::default();
        let mut warning_visible = false;
        thread::sleep(SETTLE);
        let mut active_until = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            let started = Instant::now();
            let frame = source.frame()?;
            let grabbed = started.elapsed();
            let push = stitcher.push(frame);
            let warn = gap.update(push, started);
            if trace && warn != warning_visible {
                eprintln!("babry: 长截图重叠中断 {warn}");
                warning_visible = warn;
            }
            if matches!(push, Push::Started | Push::Appended(_)) || gap.samples == 1 {
                active_until = started + ACTIVE_WINDOW;
            }
            if trace && push != Push::Unchanged {
                eprintln!(
                    "babry: 长截图 {push:?} 高度 {} 取帧 {:.1}ms 拼接 {:.1}ms",
                    stitcher.height(),
                    grabbed.as_secs_f64() * 1000.0,
                    (started.elapsed() - grabbed).as_secs_f64() * 1000.0
                );
            }
            if matches!(push, Push::Started | Push::Appended(_)) {
                // 只替换最新缩略图，编辑器忙时不积压历史预览。
                let thumbnail = stitcher.preview();
                if let Ok(mut slot) = preview.lock() {
                    *slot = thumbnail;
                }
            }
            let _ = progress.send(Progress {
                height: stitcher.height(),
                push,
                gap: warn,
            });
            if stitcher.is_full() {
                break;
            }
            let interval = if started < active_until {
                ACTIVE_INTERVAL
            } else {
                IDLE_INTERVAL
            };
            if let Some(rest) = interval.checked_sub(started.elapsed()) {
                thread::sleep(rest);
            }
        }
        Ok(stitcher)
    })
}

/// 进行中的长截图：后台线程、停止标志和进度通道。
pub struct Capture {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<Stitcher, String>>>,
    progress: Receiver<Progress>,
    preview: Arc<Mutex<Option<Preview>>>,
    first: u32,
    last: Option<Progress>,
}

impl Capture {
    /// 选区（截图物理像素）换算到输出逻辑坐标后开始取帧。
    pub fn start(
        output: &OutputInfo,
        selection: RectPx,
        physical: (u32, u32),
    ) -> Result<Self, String> {
        let region = logical_region(selection, physical, (output.width, output.height));
        let source = Source::open(output, region)?;
        let limit = height_limit(
            crate::budget::remaining()?,
            physical,
            selection,
            matches!(source, Source::X11 { .. }),
            matches!(source, Source::Kde { .. }),
        )?;
        let stop = Arc::new(AtomicBool::new(false));
        let (sender, progress) = mpsc::channel();
        let preview = Arc::new(Mutex::new(None));
        let worker = spawn_worker(source, stop.clone(), sender, preview.clone(), limit);
        Ok(Self {
            stop,
            worker: Some(worker),
            progress,
            first: 0,
            preview,
            last: None,
        })
    }

    /// 取走新进度和最新预览，只在画面或状态变化时请求重绘。
    pub fn poll(&mut self, core: &mut babry::editor_core::Core) {
        let mut changed = false;
        while let Ok(progress) = self.progress.try_recv() {
            if progress.push == Push::Started {
                self.first = progress.height;
            }
            self.last = Some(progress);
            changed = true;
        }
        // 拖动时保持手柄下的缩放比例与面板位置不变。后台照常拼接，
        // 松开后取最新缩略图；X11 也不会在拖动中销毁接收按键的小窗口。
        if matches!(
            core.pointer_drag,
            Some(babry::editor_core::PointerDrag::Trim { .. })
        ) {
            return;
        }
        if let Some(thumb) = self.preview.lock().ok().and_then(|mut s| s.take()) {
            core.preview = Some(thumb);
            core.dirty = true;
        }
        if changed {
            let text = self.status();
            if text != core.capture_status {
                core.capture_status = text;
                core.dirty = true;
            }
        }
    }

    pub fn status(&self) -> String {
        let Some(progress) = self.last else {
            return "长截图准备中…".into();
        };
        match progress.push {
            Push::Full => format!("已达上限 {} px", progress.height),
            Push::Mismatch => "画面尺寸变化，等待恢复".into(),
            Push::Lost if progress.gap => "画面未接上，请向上回滚一点".into(),
            Push::Rewound => "已回到上方，向下滚动继续".into(),
            _ if progress.height <= self.first => "请滚动选区内的页面".into(),
            _ => format!("已拼接 {} px", progress.height),
        }
    }

    /// 达到上限或取帧出错时，前端自动结束采集并恢复输入。
    pub fn is_finished(&self) -> bool {
        self.worker.as_ref().is_none_or(|w| w.is_finished())
    }

    /// 停止取帧，将已采集内容交给画布。
    pub fn finish(mut self, core: &mut babry::editor_core::Core) -> Result<(), String> {
        self.stop.store(true, Ordering::Relaxed);
        core.end_capture();
        let stitcher = self
            .worker
            .take()
            .ok_or("长截图线程不存在")?
            .join()
            .map_err(|_| "长截图线程异常退出".to_string())??;
        let full = stitcher.is_full();
        let image = stitcher.finish_image()?;
        let height = image.height();
        if std::env::var_os("BABRY_TRACE").is_some() {
            eprintln!("babry: 长图画布 {}x{height}", image.width());
        }
        core.enter_canvas(image);
        if full {
            core.ui.set_notice(
                format!("达到长截图上限，已保留 {height} px"),
                babry::native_ui::NoticeKind::Info,
                Some(Duration::from_secs(4)),
            );
        }
        Ok(())
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gap_requires_sustained_consecutive_misses_and_clears_on_recovery() {
        let mut gap = Gap::default();
        let start = Instant::now();
        let time = |ms| start + Duration::from_millis(ms);
        for recovered in [
            Push::Unchanged,
            Push::Rewound,
            Push::Appended(2),
            Push::Mismatch,
            Push::Full,
        ] {
            assert!(!gap.update(Push::Lost, time(0)));
            assert!(!gap.update(Push::Lost, time(600)));
            assert!(!gap.update(recovered, time(610)));
            assert!(!gap.update(Push::Lost, time(650)));
            assert!(!gap.update(Push::Lost, time(690)));
            assert!(!gap.update(Push::Lost, time(710)));
            assert!(!gap.update(Push::Lost, time(1049)));
            assert!(gap.update(Push::Lost, time(1050)));
            assert!(gap.update(Push::Lost, time(1090)));
            assert!(!gap.update(recovered, time(1120)));
        }
    }

    #[test]
    fn memory_limit_accounts_for_frame_size_and_live_buffers() {
        let area = RectPx::new(0, 0, 1080, 900);
        let screen = (2560, 1440);
        assert_eq!(
            height_limit(None, screen, area, false, false).unwrap(),
            MAX_HEIGHT
        );
        assert!(height_limit(Some(30_000_000), screen, area, false, false).is_err());
        let limit = height_limit(Some(120_000_000), screen, area, false, false).unwrap();
        assert!(limit > area.height && limit < MAX_HEIGHT);
        assert!(height_limit(Some(120_000_000), screen, area, false, true).unwrap() < limit);
        assert!(height_limit(Some(120_000_000), screen, area, true, false).unwrap() > limit);
    }

    #[test]
    fn logical_region_rounds_inwards_at_fractional_scale() {
        // 125%：物理 2560×1440 对应逻辑 2048×1152。
        let region = logical_region(RectPx::new(101, 51, 1001, 501), (2560, 1440), (2048, 1152));
        assert_eq!(region, RectPx::new(81, 41, 800, 400));
        let full = logical_region(RectPx::new(0, 0, 2560, 1440), (2560, 1440), (2048, 1152));
        assert_eq!(full, RectPx::new(0, 0, 2048, 1152));
    }
}
