//! 有界的 wl_shm 呈现缓冲。直到 compositor release 才重新写入该槽。
use super::client::{Globals, WaylandClientStatePtr};
use crate::{DevicePixels, Scene, Size, platform::linux::software::SoftwareRenderer};
use anyhow::{Context as _, Result, ensure};
use memmap2::MmapMut;
use resvg::tiny_skia::PixmapMut;
use std::{
    os::fd::AsFd,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    protocol::{wl_buffer, wl_shm, wl_surface},
};

// 默认自动按当前显示器物理像素面积适配（含 2% 小数缩放裕量），限制在 2.5M..=9.0M。
// 手动模式下支持 0.5M..=16.7M。更大的窗口仍降采样显示，布局/指针坐标不变。
const AUTO_MIN_PIXELS: u64 = 2_500_000;
const AUTO_MAX_PIXELS: u64 = 9_000_000;
const MIN_PIXELS: u64 = 500_000;
const MAX_PIXELS: u64 = 16_777_216;
const SLOTS: usize = 2;

static PIXEL_LIMIT: AtomicU64 = AtomicU64::new(0);
static LAST_OUTPUT_PIXELS: AtomicU64 = AtomicU64::new(0);

fn resolve_pixel_limit(configured: u64, output_pixels: Option<u64>) -> u64 {
    if configured > 0 {
        return configured.clamp(MIN_PIXELS, MAX_PIXELS);
    }
    if let Some(out) = output_pixels.filter(|&p| p > 0) {
        return out
            .saturating_add(out / 50)
            .clamp(AUTO_MIN_PIXELS, AUTO_MAX_PIXELS);
    }
    AUTO_MIN_PIXELS
}

/// Set the Wayland software rendering pixel limit per buffer.
/// Passing `None` enables automatic adaptation based on the active output resolution.
pub fn set_wayland_software_pixel_limit(limit: Option<u64>) {
    let value = match limit {
        Some(n) => n.clamp(MIN_PIXELS, MAX_PIXELS),
        None => 0,
    };
    PIXEL_LIMIT.store(value, Ordering::Relaxed);
}

/// Return the currently effective Wayland software rendering pixel limit per buffer.
pub fn wayland_software_effective_pixels() -> u64 {
    let output = match LAST_OUTPUT_PIXELS.load(Ordering::Relaxed) {
        0 => None,
        n => Some(n),
    };
    resolve_pixel_limit(PIXEL_LIMIT.load(Ordering::Relaxed), output)
}

/// Return the most recently observed Wayland output physical pixel area, if known.
pub fn wayland_software_output_pixels() -> Option<u64> {
    match LAST_OUTPUT_PIXELS.load(Ordering::Relaxed) {
        0 => None,
        n => Some(n),
    }
}

#[cfg(target_os = "linux")]
fn shared_file() -> std::io::Result<std::fs::File> {
    use std::os::fd::FromRawFd;
    // SAFETY: the name is a C string; a successful call transfers ownership of the new fd.
    let fd = unsafe { libc::memfd_create(c"babry-workbench".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { std::fs::File::from_raw_fd(fd) })
}

#[cfg(not(target_os = "linux"))]
fn shared_file() -> std::io::Result<std::fs::File> {
    tempfile::tempfile()
}

#[derive(Default)]
pub(super) struct SoftwareSurface {
    pub renderer: SoftwareRenderer,
    slots: Vec<Slot>,
}
struct Slot {
    buffer: wl_buffer::WlBuffer,
    busy: Arc<AtomicBool>,
    memory: MmapMut,
    size: (u32, u32),
}
impl Slot {
    fn new(width: u32, height: u32, globals: &Globals) -> Result<Self> {
        let len = u64::from(width) * u64::from(height) * 4;
        ensure!(
            len > 0 && len <= i32::MAX as u64,
            "invalid wl_shm buffer size"
        );
        let file = shared_file().context("create Wayland shared buffer")?;
        file.set_len(len)?;
        // SAFETY: the anonymous file has fixed length and is not exposed for mutation outside
        // this process. The compositor only reads after attach/commit and until release.
        let memory = unsafe { MmapMut::map_mut(&file) }?;
        let pool = globals
            .shm
            .create_pool(file.as_fd(), len as i32, &globals.qh, ());
        let busy = Arc::new(AtomicBool::new(false));
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            (width * 4) as i32,
            wl_shm::Format::Argb8888,
            &globals.qh,
            busy.clone(),
        );
        pool.destroy();
        Ok(Self {
            buffer,
            busy,
            memory,
            size: (width, height),
        })
    }
    fn is_free(&self) -> bool {
        !self.busy.load(Ordering::Acquire)
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

impl SoftwareSurface {
    pub(super) fn draw(
        &mut self,
        scene: &Scene,
        logical: Size<DevicePixels>,
        surface: &wl_surface::WlSurface,
        globals: &Globals,
        viewporter: bool,
        output_pixels: Option<u64>,
    ) -> Result<bool> {
        if let Some(p) = output_pixels.filter(|&p| p > 0) {
            LAST_OUTPUT_PIXELS.store(p, Ordering::Relaxed);
        }
        let limit = resolve_pixel_limit(PIXEL_LIMIT.load(Ordering::Relaxed), output_pixels);
        let (w, h) = (
            logical.width.0.max(1) as u32,
            logical.height.0.max(1) as u32,
        );
        let area = u64::from(w) * u64::from(h);
        // 无 viewporter 时必须保持整数 buffer-scale；不向服务器提交恶意/损坏的大尺寸。
        ensure!(
            viewporter || area <= limit,
            "large window requires Wayland viewporter"
        );
        let scale = ((limit as f64 / area as f64).sqrt().min(1.)) as f32;
        let (width, height) = (
            (w as f32 * scale).floor().max(1.) as u32,
            (h as f32 * scale).floor().max(1.) as u32,
        );
        // 先释放闲置的异尺寸缓冲；如果合成器尚未释放两槽，本帧延后，不追加第三槽。
        self.slots
            .retain(|slot| slot.size == (width, height) || !slot.is_free());
        let i = match self.slots.iter().position(|slot| slot.is_free()) {
            Some(i) => i,
            None if self.slots.len() < SLOTS => {
                self.slots.push(Slot::new(width, height, globals)?);
                self.slots.len() - 1
            }
            None => return Ok(false),
        };
        let slot = &mut self.slots[i];
        let pixmap = PixmapMut::from_bytes(&mut slot.memory, width, height)
            .context("invalid Wayland framebuffer")?;
        self.renderer.draw(scene, pixmap, scale, 0);
        slot.busy.store(true, Ordering::Release);
        surface.attach(Some(&slot.buffer), 0, 0);
        surface.damage_buffer(0, 0, width as i32, height as i32);
        // Window::completed_frame commits both the buffer and the frame callback together.
        Ok(true)
    }
}
impl Dispatch<wl_buffer::WlBuffer, Arc<AtomicBool>> for WaylandClientStatePtr {
    fn event(
        _: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        busy: &Arc<AtomicBool>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            busy.store(false, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_pixel_limit_adapts_automatically_and_clamps_manual() {
        assert_eq!(resolve_pixel_limit(0, None), AUTO_MIN_PIXELS);
        assert_eq!(resolve_pixel_limit(0, Some(1920 * 1080)), AUTO_MIN_PIXELS);
        assert_eq!(resolve_pixel_limit(0, Some(2560 * 1440)), 3_760_128);
        assert_eq!(resolve_pixel_limit(0, Some(1440 * 2560)), 3_760_128);
        assert_eq!(resolve_pixel_limit(0, Some(3440 * 1440)), 5_052_672);
        assert_eq!(resolve_pixel_limit(0, Some(3840 * 2160)), 8_460_288);
        assert_eq!(resolve_pixel_limit(0, Some(5120 * 2880)), AUTO_MAX_PIXELS);

        assert_eq!(resolve_pixel_limit(100, Some(3840 * 2160)), MIN_PIXELS);
        assert_eq!(resolve_pixel_limit(4_000_000, None), 4_000_000);
        assert_eq!(resolve_pixel_limit(99_000_000, None), MAX_PIXELS);
    }
}
