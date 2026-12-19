//! X11 用有界的行缓冲提交普通 XImage，不依赖 DRI3 或 Vulkan WSI。
use crate::{DevicePixels, Scene, Size, platform::linux::software::SoftwareRenderer};
use anyhow::{Result, ensure};
use resvg::tiny_skia::PixmapMut;
use std::rc::Rc;
use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::xproto::{ConnectionExt, CreateGCAux, Gcontext, ImageFormat, ImageOrder, Window},
    xcb_ffi::XCBConnection,
};

pub(super) struct SoftwareSurface {
    pub renderer: SoftwareRenderer,
    xcb: Rc<XCBConnection>,
    gc: Gcontext,
    window: Window,
    depth: u8,
    scratch: Vec<u8>,
}
impl SoftwareSurface {
    pub(super) fn new(xcb: &Rc<XCBConnection>, window: Window, depth: u8) -> Result<Self> {
        let setup = xcb.setup();
        ensure!(
            setup.image_byte_order == ImageOrder::LSB_FIRST
                && setup
                    .pixmap_formats
                    .iter()
                    .any(|f| f.depth == depth && f.bits_per_pixel == 32 && f.scanline_pad == 32),
            "X11 workbench requires a little-endian 32-bit pixel format"
        );
        let gc = xcb.generate_id()?;
        xcb.create_gc(gc, window, &CreateGCAux::new().graphics_exposures(0))?
            .check()?;
        Ok(Self {
            renderer: SoftwareRenderer::default(),
            xcb: xcb.clone(),
            gc,
            window,
            depth,
            scratch: Vec::new(),
        })
    }
    pub(super) fn draw(&mut self, scene: &Scene, size: Size<DevicePixels>) -> Result<()> {
        let (w, h) = (size.width.0.max(1) as usize, size.height.0.max(1) as usize);
        let stride = w * 4;
        let capacity = self
            .xcb
            .maximum_request_bytes()
            .min(256 * 1024)
            .saturating_sub(64);
        ensure!(
            stride <= capacity && h <= i16::MAX as usize,
            "X11 window exceeds software surface dimensions"
        );
        let rows = (capacity / stride).min(h);
        self.scratch.resize(rows * stride, 0);
        for top in (0..h).step_by(rows) {
            let count = rows.min(h - top);
            let data = &mut self.scratch[..count * stride];
            let pixmap = PixmapMut::from_bytes(data, w as u32, count as u32)
                .expect("valid strip dimensions");
            self.renderer.draw(scene, pixmap, 1., top as u32);
            // 普通 X11 PutImage 会复制这段数据；调用返回后即可复用条带。
            self.xcb.put_image(
                ImageFormat::Z_PIXMAP,
                self.window,
                self.gc,
                w as u16,
                count as u16,
                0,
                top as i16,
                0,
                self.depth,
                data,
            )?;
        }
        self.xcb.flush()?;
        Ok(())
    }
}
impl Drop for SoftwareSurface {
    fn drop(&mut self) {
        let _ = self.xcb.free_gc(self.gc);
    }
}
