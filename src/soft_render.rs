//! 整帧软件合成：截图/长图 + 标注 + 选区遮罩 + 工具栏，输出一块屏幕大小的
//! 预乘 RGBA 缓冲区。
//!
//! Wayland 截图编辑使用子表面场景（`scene.rs`），只重绘变化的瓦片；长图画布需要
//! 滚动、X11 没有子表面，这两种情况用这里的整帧合成。标注图层缓存起来，只在标注
//! 或视图变化时重新光栅化。
use crate::{
    core::RectPx,
    editor_core::Core,
    marks::{self, Mark, PreviewCache},
    native_ui::{self, Backdrop, BoxF},
};
use tiny_skia::{Color, Paint, PixmapMut, PixmapPaint, Rect, Transform};

const BACKGROUND: [u8; 4] = [24, 26, 30, 255];
const MASK: [u8; 4] = [0, 0, 0, 0x99];
const CARET: [u8; 4] = [0x9d, 0xc8, 0xff, 0xff];

#[derive(Default)]
pub struct SoftCache {
    layer: Option<tiny_skia::Pixmap>,
    // 整帧后端保留可见页面的图层，按损伤区域刷新，不重算页面另一端的笔迹。
    origin: Option<(i32, i32)>,
    preview: PreviewCache,
    scratch: Vec<u8>,
}

impl SoftCache {
    pub fn invalidate(&mut self) {
        self.origin = None;
        self.preview = PreviewCache::default();
    }

    fn update_layer(
        &mut self,
        visible: RectPx,
        core: &mut Core,
        history: (&[Mark], usize),
    ) -> Result<&tiny_skia::Pixmap, String> {
        let (marks, committed) = history;
        let (stable, overlay) = marks.split_at(committed);
        let size = (visible.width, visible.height);
        let origin = (visible.x, visible.y);
        let mut reset = self.origin != Some(origin);
        if self.layer.as_ref().map(|l| (l.width(), l.height())) != Some(size) {
            self.layer = tiny_skia::Pixmap::new(size.0, size.1);
            reset = true;
        }
        let layer = self.layer.as_mut().ok_or("标注图层尺寸无效")?;
        let mut damage = std::mem::take(&mut core.damaged);
        if reset {
            layer.fill(Color::TRANSPARENT);
            damage.extend(marks.iter().filter_map(Mark::bounds));
        }
        // 不随笔尖移动的物理网格：同一瓦片复用已提交笔迹和正在画的效果采样。
        const TILE: u32 = 256;
        let mut dirty = std::collections::BTreeSet::new();
        for damage in damage {
            let Some(r) = marks::intersect(visible, damage) else {
                continue;
            };
            for y in (r.y - visible.y) as u32 / TILE..=(r.bottom() - 1 - visible.y) as u32 / TILE {
                for x in (r.x - visible.x) as u32 / TILE..=(r.right() - 1 - visible.x) as u32 / TILE
                {
                    dirty.insert((y * TILE, x * TILE));
                }
            }
        }
        self.preview.prepare(core.history_epoch);
        let mut preview_error = None;
        for (y, x) in dirty {
            let (w, h) = (TILE.min(size.0 - x), TILE.min(size.1 - y));
            let bytes = w as usize * 4;
            self.scratch.resize(bytes * h as usize, 0);
            self.scratch.fill(0);
            let mut tile = PixmapMut::from_bytes(&mut self.scratch, w, h).ok_or("瓦片尺寸无效")?;
            if let Err(error) = self.preview.render_layer(
                &mut tile,
                (visible.x + x as i32, visible.y + y as i32),
                stable,
                overlay,
                &core.source,
                &mut core.fonts,
            ) {
                // 特效采样超预算时保留上一帧的瓦片，仍允许撤销、取消等操作。
                preview_error.get_or_insert(error);
                continue;
            }
            for (row, src) in self.scratch.chunks_exact(bytes).enumerate() {
                let offset = ((y as usize + row) * size.0 as usize + x as usize) * 4;
                layer.data_mut()[offset..offset + bytes].copy_from_slice(src);
            }
        }
        if let Some(error) = preview_error {
            core.ui.error = Some(error);
        }
        self.origin = Some(origin);
        Ok(layer)
    }
}

/// 只重绘画面内部的脏矩形。调用方已确认这是原尺寸截图、底图不透明，且损伤不碰选框、控件或提示。
/// 该矩形以外保留上一次提交给 X11 的像素，不在整屏上做通道交换。
pub fn render_stroke_damage(
    frame: &mut [u8],
    size: (u32, u32),
    core: &mut Core,
    history: (&[Mark], usize),
    damage: RectPx,
    cache: &mut SoftCache,
) -> Result<(), String> {
    let screen = RectPx::new(0, 0, size.0, size.1);
    let layer = cache.update_layer(screen, core, history)?;
    if let Some(error) = &core.ui.error {
        // 让上层回退到整帧绘制，把错误提示一并显示出来。
        return Err(error.clone());
    }
    let stride = size.0 as usize * 4;
    let row_bytes = damage.width as usize * 4;
    for y in damage.y..damage.bottom() {
        let start = y as usize * stride + damage.x as usize * 4;
        let end = start + row_bytes;
        let out = &mut frame[start..end];
        core.source.read_row(damage.x, y, out);
        for (dst, src) in out
            .chunks_exact_mut(4)
            .zip(layer.data()[start..end].chunks_exact(4))
        {
            match src[3] {
                0 => {}
                255 => dst.copy_from_slice(src),
                alpha => {
                    let opacity = 255 - u16::from(alpha);
                    for c in 0..3 {
                        dst[c] = src[c] + ((u16::from(dst[c]) * opacity + 127) / 255) as u8;
                    }
                    // 底图不透明；橡皮清的是上面的透明图层，而非底图。
                }
            }
        }
    }
    Ok(())
}

fn fill(target: &mut PixmapMut<'_>, rect: (f32, f32, f32, f32), color: [u8; 4]) {
    if let Some(r) = Rect::from_xywh(rect.0, rect.1, rect.2, rect.3) {
        let mut paint = Paint::default();
        paint.set_color_rgba8(color[0], color[1], color[2], color[3]);
        target.fill_rect(r, &paint, Transform::identity(), None);
    }
}

/// 把 `core` 的当前状态合成到 `frame`（屏幕物理尺寸 `size`，预乘 RGBA）。
/// `marks` 是已提交标注加上正在绘制的标注，`caret` 为图像坐标中的文字光标。
pub fn render(
    frame: &mut [u8],
    size: (u32, u32),
    core: &mut Core,
    history: (&[Mark], usize),
    caret: Option<RectPx>,
    cache: &mut SoftCache,
) -> Result<(), String> {
    let (width, height) = size;
    if core.capturing {
        return render_capture(frame, size, core);
    }
    let view = core.view;
    let row_bytes = width as usize * 4;
    // 长图画布：页面只显示在窗口（原选区）里，窗口外是原截图；普通截图整屏就是图像。
    let area = if core.canvas {
        core.window
    } else {
        RectPx::new(0, 0, width, height)
    };
    let origin = (area.x + view.0, area.y + view.1);
    // 1) 底图：图像行直接读入，图像外部填充背景色。
    for (y, line) in frame.chunks_exact_mut(row_bytes).enumerate() {
        let y = y as i32;
        match &core.backdrop {
            Some(backdrop) if core.canvas => backdrop.read_row(0, y, line),
            _ => line.fill(0),
        }
        if y >= area.y && y < area.bottom() {
            let start = area.x.max(0) as usize * 4;
            let end = (area.right().min(width as i32).max(0) as usize * 4).max(start);
            core.source.read_row(
                origin.0 + (start / 4) as i32 - area.x,
                origin.1 + y - area.y,
                &mut line[start..end],
            );
        }
        for pixel in line.chunks_exact_mut(4) {
            if pixel[3] == 0 {
                pixel.copy_from_slice(&BACKGROUND);
            }
        }
    }
    // 2) 仅刷新脏瓦片，再把合成好的标注平面叠到这一帧。
    let visible = RectPx::new(origin.0, origin.1, area.width.max(1), area.height.max(1));
    let layer = cache.update_layer(visible, core, history)?;
    let mut target = PixmapMut::from_bytes(frame, width, height).ok_or("帧尺寸无效")?;
    target.draw_pixmap(
        area.x,
        area.y,
        layer.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
    // 滚动条：长图画布窗口右侧的细条，表示当前可见的位置。
    if core.canvas && core.source.height() > area.height {
        let total = core.source.height() as f32;
        let thumb = (area.height as f32 * area.height as f32 / total).max(24.0);
        let offset = (origin.1 as f32 / (total - area.height as f32).max(1.0))
            * (area.height as f32 - thumb);
        let bar = (4.0 * core.scale()).round();
        fill(
            &mut target,
            (
                (area.right() as f32 - bar - 3.0),
                area.y as f32 + offset,
                bar,
                thumb,
            ),
            [255, 255, 255, 150],
        );
    }
    // 3) 选区遮罩、边框和手柄（长图画布的选区就是整张图，不显示）。
    let scale = core.scale();
    let transform = Transform::from_scale(scale, scale);
    let s = core.ui_selection();
    {
        let (w, h) = (width as f32, height as f32);
        let l = (s.x * scale).round().clamp(0.0, w);
        let t = (s.y * scale).round().clamp(0.0, h);
        let r = ((s.x + s.width) * scale).round().clamp(l, w);
        let b = ((s.y + s.height) * scale).round().clamp(t, h);
        for rect in [
            (0.0, 0.0, w, t),
            (0.0, b, w, h - b),
            (0.0, t, l, b - t),
            (r, t, w - r, b - t),
        ] {
            fill(&mut target, rect, MASK);
        }
        let border_color = native_ui::selection_border(core.ui.dark);
        let glow_color = [border_color[0], border_color[1], border_color[2], 52];
        let glow = (5.0 * scale).round().max(2.0);
        let glow_half = glow / 2.0;
        for rect in [
            (l - glow_half, t - glow_half, r - l + glow, glow),
            (l - glow_half, b - glow_half, r - l + glow, glow),
            (l - glow_half, t - glow_half, glow, b - t + glow),
            (r - glow_half, t - glow_half, glow, b - t + glow),
        ] {
            fill(&mut target, rect, glow_color);
        }
        let border = (2.0 * scale).round().max(1.0);
        let half = border / 2.0;
        for rect in [
            (l - half, t - half, r - l + border, border),
            (l - half, b - half, r - l + border, border),
            (l - half, t - half, border, b - t + border),
            (r - half, t - half, border, b - t + border),
        ] {
            fill(&mut target, rect, border_color);
        }
        // 长图画布的窗口不能拉伸，不显示手柄。
        if !core.canvas {
            for handle in native_ui::handle_boxes(s) {
                native_ui::draw_handle(frame, size, transform, handle, core.ui.dark)?;
            }
        }
    }
    // 4) 文字光标。
    if let Some(c) = caret {
        let mut target = PixmapMut::from_bytes(frame, width, height).ok_or("帧尺寸无效")?;
        fill(
            &mut target,
            (
                (c.x - view.0) as f32,
                (c.y - view.1) as f32,
                (2.0 * scale).round(),
                (c.height as f32).max(8.0),
            ),
            CARET,
        );
    }
    // 5) 尺寸标签、工具栏、菜单、Tooltip 和提示横幅，与场景路径使用同一套磨砂绘制函数。
    let logical = core.logical;
    let snapped = core.snapped;
    let ui = &core.ui;
    let fonts = &mut core.fonts;
    let bg = Some(Backdrop::LiveFrame);
    if !ui.editing {
        let text = if snapped {
            format!(
                "{} × {} · 已吸附",
                core.selection.width, core.selection.height
            )
        } else {
            format!("{} × {}", core.selection.width, core.selection.height)
        };
        let b = native_ui::label_box(s, &text, fonts, ui.grid);
        native_ui::draw_label(
            frame, size, transform, b, &text, fonts, bg, ui.dark, snapped,
        )?;
    } else {
        native_ui::draw_toolbar(frame, size, transform, logical, s, ui, fonts, bg)?;
        if ui.menu.is_some() {
            native_ui::draw_menu(frame, size, transform, logical, s, ui, fonts, bg)?;
        }
        if let Some((tb, label)) = ui.tooltip(logical, s, fonts) {
            native_ui::draw_tooltip(frame, size, transform, tb, label, fonts, bg, ui.dark)?;
        }
    }
    if let Some((message, kind)) = ui.active_banner() {
        let b: BoxF = native_ui::banner_box(logical, message, fonts, ui.grid);
        native_ui::draw_notice(frame, size, transform, b, message, kind, fonts, bg, ui.dark)?;
    }
    Ok(())
}

/// 长截图进行中：整帧透明，只在截图区域外画边框、进度和工具栏，
/// 这样合成器截到的选区内容就是下方窗口本身。
fn render_capture(frame: &mut [u8], size: (u32, u32), core: &mut Core) -> Result<(), String> {
    frame.fill(0);
    let scale = core.scale();
    let transform = Transform::from_scale(scale, scale);
    let s = core.ui_selection();
    let border_color = native_ui::selection_border(core.ui.dark);
    {
        let mut target = PixmapMut::from_bytes(frame, size.0, size.1).ok_or("帧尺寸无效")?;
        // 边框整体放在选区外侧，并留出 1 个逻辑像素间隙，分数缩放下也不会被截到。
        let (gap, border) = ((1.0 * scale).ceil(), (2.0 * scale).round().max(1.0));
        let l = (s.x * scale).floor() - gap - border;
        let t = (s.y * scale).floor() - gap - border;
        let r = ((s.x + s.width) * scale).ceil() + gap;
        let b = ((s.y + s.height) * scale).ceil() + gap;
        for rect in [
            (l, t, r - l + border, border),
            (l, b, r - l + border, border),
            (l, t, border, b - t + border),
            (r, t, border, b - t + border),
        ] {
            fill(&mut target, rect, border_color);
        }
    }
    let logical = core.logical;
    let dark = core.ui.dark;
    let grid = core.ui.grid;
    let fonts = &mut core.fonts;
    let label = native_ui::label_box(s, &core.capture_status, fonts, grid);
    native_ui::draw_label(
        frame,
        size,
        transform,
        label,
        &core.capture_status,
        fonts,
        None,
        dark,
        false,
    )?;
    native_ui::draw_toolbar(frame, size, transform, logical, s, &core.ui, fonts, None)
}
