//! 软件合成：截图/长图 + 标注 + 选区遮罩 + 工具栏，输出一块屏幕大小的
//! 预乘 RGBA 缓冲区。
//!
//! Wayland 截图编辑使用子表面场景（`scene.rs`），只重绘变化的瓦片；长图画布需要
//! 滚动、X11 没有子表面，这两种情况用这里的合成。长图保留画布外的静态像素，标注只在内容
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
    // 两个 wl_shm 槽位内的旧内容可能与上次提交给合成器的内容不同。
    slots: [Option<Vec<RectPx>>; 2],
    presented: Vec<RectPx>,
}

impl SoftCache {
    pub fn invalidate_buffers(&mut self) {
        self.slots = [None, None];
        self.presented.clear();
    }

    pub fn invalidate(&mut self) {
        self.invalidate_buffers();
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
    render_buffer(frame, size, core, history, caret, cache, None).map(|_| ())
}

// 仅合并相交区域，避免远处的工具栏、横幅把整块静态背景带入重绘。
// 各区域只能交换一次红蓝通道，因此合并后的矩形也必须检查是否相交。
fn add_region(regions: &mut Vec<RectPx>, mut rect: RectPx) {
    while let Some(i) = regions
        .iter()
        .position(|&other| marks::intersect(rect, other).is_some())
    {
        rect = marks::union(Some(rect), regions.swap_remove(i));
    }
    regions.push(rect);
}

fn canvas_regions(core: &mut Core, screen: RectPx) -> Vec<RectPx> {
    let scale = core.scale();
    let selected = core.ui_selection();
    let ui = &core.ui;
    let margin = ui.hud.shadow_margin();
    let mut regions = vec![core.window];
    let mut add = |b: BoxF| {
        // 含阴影、磨砂玻璃的背景采样范围。
        let pad = (margin * scale + 32.).ceil() as i32;
        let x = (b.x * scale).floor() as i32 - pad;
        let y = (b.y * scale).floor() as i32 - pad;
        let right = ((b.x + b.width) * scale).ceil() as i32 + pad;
        let bottom = ((b.y + b.height) * scale).ceil() as i32 + pad;
        let rect = RectPx::new(x, y, (right - x) as u32, (bottom - y) as u32);
        if let Some(rect) = marks::intersect(rect, screen) {
            add_region(&mut regions, rect);
        }
    };
    add(selected);
    if let Some(l) = core.overview() {
        add(l.panel);
    }
    add(ui.toolbar(core.logical, selected));
    if let Some(menu) = ui.menu {
        add(ui.menu_box(core.logical, selected, menu));
    }
    if let Some((box_, _)) = ui.popup(core.logical, selected, &mut core.fonts) {
        add(box_);
    }
    if let Some((text, _)) = ui.active_banner() {
        add(ui.hud.banner_box(
            core.logical,
            text,
            &mut core.fonts,
            ui.grid,
        ));
    }
    regions
}

/// 返回本帧需要交换通道并提交的互不相交的物理矩形。调用方不保留旧像素时传入 None。
pub fn render_buffer(
    frame: &mut [u8],
    size: (u32, u32),
    core: &mut Core,
    history: (&[Mark], usize),
    caret: Option<RectPx>,
    cache: &mut SoftCache,
    slot: Option<usize>,
) -> Result<Vec<RectPx>, String> {
    let screen = RectPx::new(0, 0, size.0, size.1);
    if core.capturing {
        cache.invalidate_buffers();
        render_capture(frame, size, core)?;
        return Ok(vec![screen]);
    }
    let (width, height) = size;
    let view = core.view;
    let row_bytes = width as usize * 4;
    // 长图画布：页面只显示在窗口（原选区）里，窗口外是原截图；普通截图整屏就是图像。
    let area = if core.canvas {
        core.window
    } else {
        RectPx::new(0, 0, width, height)
    };
    let origin = (area.x + view.0, area.y + view.1);
    // UI 的错误横幅可能由本帧标注渲染产生，先刷新标注，再计算损伤。
    if history.0.is_empty() {
        core.damaged.clear();
        if cache.layer.take().is_some() {
            cache.origin = None;
            cache.preview = PreviewCache::default();
        }
    } else {
        let visible = RectPx::new(origin.0, origin.1, area.width.max(1), area.height.max(1));
        cache.update_layer(visible, core, history)?;
    }
    let current = if slot.is_some() && core.canvas && core.ui.editing && caret.is_none() {
        canvas_regions(core, screen)
    } else {
        vec![screen]
    };
    let damage = if let Some(old) = slot.and_then(|i| cache.slots[i].as_ref()) {
        let mut regions = current.clone();
        for &rect in old.iter().chain(&cache.presented) {
            add_region(&mut regions, rect);
        }
        regions
    } else {
        vec![screen]
    };
    for dirty in &damage {
        let start_x = dirty.x as usize * 4;
        let end_x = dirty.right() as usize * 4;
        for y in dirty.y..dirty.bottom() {
            let off = y as usize * row_bytes;
            let line = &mut frame[off + start_x..off + end_x];
            let background = |x, out: &mut [u8]| {
                if !out.is_empty() {
                    match &core.backdrop {
                        Some(backdrop) if core.canvas => backdrop.read_row(x, y, out),
                        _ => out.fill(0),
                    }
                }
            };
            let left = area.x.max(dirty.x);
            let right = area.right().min(dirty.right());
            if y >= area.y && y < area.bottom() && right > left {
                let start = (left - dirty.x) as usize * 4;
                let end = (right - dirty.x) as usize * 4;
                background(dirty.x, &mut line[..start]);
                core.source.read_row(
                    origin.0 + left - area.x,
                    origin.1 + y - area.y,
                    &mut line[start..end],
                );
                background(right, &mut line[end..]);
            } else {
                background(dirty.x, line);
            }
            for pixel in line.chunks_exact_mut(4) {
                if pixel[3] == 0 {
                    pixel.copy_from_slice(&BACKGROUND);
                }
            }
        }
    }
    let mut target = PixmapMut::from_bytes(frame, width, height).ok_or("帧尺寸无效")?;
    if let Some(layer) = &cache.layer {
        target.draw_pixmap(
            area.x,
            area.y,
            layer.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    let graphite = core.ui.hud.uses_graphite(core.ui.dark);
    // 被裁掉的部分仍可滚回查看和恢复，暗色遮罩只存在于编辑器。
    if core.canvas && core.preview.is_some() {
        let h = area.height as i32;
        let a = (core.selection.y - origin.1).clamp(0, h);
        let b = (core.selection.bottom() - origin.1).clamp(0, h);
        for (y, rows) in [(0, a), (b, h - b)] {
            if rows > 0 {
                fill(
                    &mut target,
                    (
                        area.x as f32,
                        (area.y + y) as f32,
                        area.width as f32,
                        rows as f32,
                    ),
                    if graphite {
                        [15, 16, 18, 175]
                    } else {
                        [5, 11, 22, 175]
                    },
                );
            }
        }
        for row in [core.selection.y, core.selection.bottom()] {
            let y = row - origin.1;
            if row > 0 && row < core.source.height() as i32 && (0..h).contains(&y) {
                fill(
                    &mut target,
                    (area.x as f32, (area.y + y) as f32, area.width as f32, 2.),
                    if graphite {
                        native_ui::GRAPHITE_GREEN
                    } else {
                        [50, 210, 165, 255]
                    },
                );
            }
        }
    }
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
            if graphite {
                [224, 226, 230, 150]
            } else {
                [255, 255, 255, 150]
            },
        );
    }
    // 3) 选区遮罩、边框和手柄。长图画布用固定视窗，裁剪手柄单独绘制在预览框内。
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
            for dirty in &damage {
                // 缓冲区其余部分已经带有遮罩，不能再叠加一次。
                let x = rect.0.max(dirty.x as f32);
                let y = rect.1.max(dirty.y as f32);
                let right = (rect.0 + rect.2).min(dirty.right() as f32);
                let bottom = (rect.1 + rect.3).min(dirty.bottom() as f32);
                if right > x && bottom > y {
                    fill(&mut target, (x, y, right - x, bottom - y), MASK);
                }
            }
        }
        let border_color = core.ui.hud.selection_border(core.ui.dark);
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
            for handle in core.ui.hud.handle_boxes(s) {
                core.ui
                    .hud
                    .draw_handle(frame, size, transform, handle, core.ui.dark)?;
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
    if let (Some(layout), Some(page)) = (core.overview(), &core.preview) {
        native_ui::overview::draw(
            &core.ui.hud,
            frame,
            size,
            transform,
            layout,
            page,
            core.selection,
            Some(core.visible()),
            core.ui.dark,
            &mut core.fonts,
        )?;
    }
    let label = core.selection_label();
    let ui = &core.ui;
    let fonts = &mut core.fonts;
    let bg = ui.hud.needs_backdrop().then_some(Backdrop::LiveFrame);
    if let Some((text, snapped)) = label {
        let b = native_ui::selection_label_box(s, &text, fonts, ui, logical);
        ui.hud
            .draw_label(frame, size, transform, b, &text, fonts, bg, ui.dark, snapped)?;
    }
    if ui.editing && !ui.picker.sampling {
        native_ui::draw_toolbar(frame, size, transform, logical, s, ui, fonts, bg)?;
        if ui.menu.is_some() {
            native_ui::draw_menu(frame, size, transform, logical, s, ui, fonts, bg)?;
        }
        if let Some((tb, label)) = ui.popup(logical, s, fonts) {
            native_ui::draw_popup(frame, size, transform, tb, label, fonts, bg, ui)?;
        }
    }
    if let Some((message, kind)) = ui.active_banner() {
        let b: BoxF = ui.hud.banner_box(logical, message, fonts, ui.grid);
        ui.hud
            .draw_notice(frame, size, transform, b, message, kind, fonts, bg, ui.dark)?;
    }
    if let Some(i) = slot {
        cache.slots[i] = Some(current.clone());
        cache.presented = current;
    } else {
        cache.invalidate_buffers();
    }
    Ok(damage)
}

/// 长截图进行中：整帧透明，只在截图区域外画边框、进度、预览和工具栏，
/// 这样合成器截到的选区内容就是下方窗口本身。
fn render_capture(frame: &mut [u8], size: (u32, u32), core: &mut Core) -> Result<(), String> {
    frame.fill(0);
    let scale = core.scale();
    let transform = Transform::from_scale(scale, scale);
    let s = core.ui_selection();
    let border_color = core.ui.hud.selection_border(core.ui.dark);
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
    let margin = core.ui.hud.shadow_margin();
    if let (Some(layout), Some(page)) = (core.overview(), &core.preview) {
        native_ui::overview::draw(
            &core.ui.hud,
            frame,
            size,
            transform,
            layout,
            page,
            core.preview_crop(page),
            None,
            dark,
            &mut core.fonts,
        )?;
        clear_overlap(frame, size, core.selection, layout.panel, scale, margin);
    }
    let fonts = &mut core.fonts;
    let label = core.ui.hud.label_box(s, &core.capture_status, fonts, grid);
    core.ui.hud.draw_label(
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
    // 文字宽度变化也会改变阴影。即使只有几行进入截图，固定标题栏
    // 的逐行比较也会失效。标签没有可用位置时优先保证取帧区域透明。
    clear_overlap(frame, size, core.selection, label, scale, margin);
    native_ui::draw_toolbar(frame, size, transform, logical, s, &core.ui, fonts, None)?;
    let toolbar = core.ui.toolbar(logical, s);
    // 用户可将停止按钮拖进区域，此时必须保留按钮本体。
    if toolbar.y + toolbar.height <= s.y
        || toolbar.y >= s.y + s.height
        || toolbar.x + toolbar.width <= s.x
        || toolbar.x >= s.x + s.width
    {
        clear_overlap(frame, size, core.selection, toolbar, scale, margin);
    }
    Ok(())
}

/// 只处理控件周围可能越界的像素，避免额外清空整个选区。
fn clear_overlap(
    frame: &mut [u8],
    size: (u32, u32),
    selection: RectPx,
    panel: BoxF,
    scale: f32,
    margin: f32,
) {
    let pad = margin + 8.;
    let panel = RectPx::new(
        ((panel.x - pad) * scale).floor() as i32,
        ((panel.y - pad) * scale).floor() as i32,
        ((panel.width + pad * 2.) * scale).ceil() as u32,
        ((panel.height + pad * 2.) * scale).ceil() as u32,
    );
    let visible = selection.clamp_to(RectPx::new(0, 0, size.0, size.1));
    if let Some(r) = marks::intersect(panel, visible) {
        for y in r.y..r.bottom() {
            let start = (y as usize * size.0 as usize + r.x as usize) * 4;
            frame[start..start + r.width as usize * 4].fill(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{editor_core::CoreInit, shm_image::ShmImage};
    #[test]
    fn rotating_buffers_match_full_canvas_after_scroll_and_panel_changes() {
        let size = (1600, 1000);
        let mut source = ShmImage::new(1600, 1000, 6400).unwrap();
        for px in source.bytes_mut().chunks_exact_mut(4) {
            px.copy_from_slice(&[15, 100, 240, 255]);
        }
        let mut core = Core::new(CoreInit {
            source: source.into(),
            physical: size,
            logical: (1280, 800),
            selection: RectPx::new(340, 135, 520, 480),
            direct_edit: true,
            canvas: false,
            save_dir: Default::default(),
            output: None,
            candidates: None,
            settings: Default::default(),
        });
        let mut page = ShmImage::new(520, 1700, 2080).unwrap();
        for (i, px) in page.bytes_mut().chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(&[199, (i / 520) as u8, 17, 255]);
        }
        core.enter_canvas(page);
        core.ui.grid = 0.8;
        let mut cache = SoftCache::default();
        let mut buffers = [vec![0; 6400000], vec![0; 6400000]];
        let mut full = vec![0; 6400000];
        let mut reference = SoftCache::default();
        let mut stroke = Mark::new(marks::PEN, 100., 325., [20, 40, 180, 255], 12);
        stroke.update(240., 510.);
        let history = (&[stroke][..], 1);
        for (i, slot) in [0, 1, 0, 1, 1, 0, 1, 0, 1, 0, 1, 0, 1]
            .into_iter()
            .enumerate()
        {
            let history = if (7..11).contains(&i) {
                (&[][..], 0)
            } else {
                history
            };
            core.scroll_view(27.);
            match i {
                2 => core.ui.menu = Some(native_ui::Menu::Colors),
                3 => {
                    core.ui.menu = None;
                    core.ui.toolbar_position = Some((550., 44.));
                }
                4 => core.ui.toolbar_position = Some((10., 580.)),
                5 => core.ui.error = Some("export error".into()),
                6 => core.ui.error = None,
                7 => core.ui.toolbar_position = Some((870., 695.)),
                8 => core
                    .ui
                    .set_notice("saving", native_ui::NoticeKind::Info, None),
                10 => core.ui.notice = None,
                _ => {}
            }
            render(&mut full, size, &mut core, history, None, &mut reference).unwrap();
            for px in full.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
            let frame = &mut buffers[slot];
            let dirty = render_buffer(
                frame,
                size,
                &mut core,
                history,
                None,
                &mut cache,
                Some(slot),
            )
            .unwrap();
            if i == 2 || i == 8 {
                assert!(dirty.iter().map(|r| r.width * r.height).sum::<u32>() < size.0 * size.1);
            }
            if i == 9 {
                assert!(cache.layer.is_none());
                assert!(dirty.len() > 1);
            }
            for dirty in &dirty {
                for y in dirty.y..dirty.bottom() {
                    let start = (y as usize * 1600 + dirty.x as usize) * 4;
                    for px in frame[start..start + dirty.width as usize * 4].chunks_exact_mut(4) {
                        px.swap(0, 2);
                    }
                }
            }
            if let Some(pos) = frame.iter().zip(&full).position(|(a, b)| a != b) {
                panic!(
                    "frame {i}, mismatch at ({}, {}), dirty {dirty:?}",
                    pos / 4 % 1600,
                    pos / 6400
                );
            }
        }
    }

    #[test]
    fn capture_status_changes_leave_selected_pixels_transparent() {
        let size = (1280, 800);
        let selection = RectPx::new(42, 62, 526, 666);
        let mut core = Core::new(CoreInit {
            source: ShmImage::new(size.0, size.1, size.0 * 4).unwrap().into(),
            physical: size,
            logical: size,
            selection,
            direct_edit: true,
            canvas: false,
            save_dir: Default::default(),
            output: None,
            candidates: None,
            settings: Default::default(),
        });
        core.ui.longshot = true;
        core.capturing = true;
        core.preview = crate::stitch::Preview::from_image(&ShmImage::new(526, 2300, 2104).unwrap());
        let overview = core.overview().unwrap();
        assert!(overview.panel.x >= selection.right() as f32);
        let mut frame = vec![0; size.0 as usize * size.1 as usize * 4];
        for message in ["长截图准备中…", "已拼接 12000 px", "请滚动选区内的页面"]
        {
            core.capture_status = message.into();
            render_capture(&mut frame, size, &mut core).unwrap();
            assert!(frame.iter().any(|&v| v != 0));
            for y in selection.y..selection.bottom() {
                let start = (y as usize * size.0 as usize + selection.x as usize) * 4;
                assert!(
                    frame[start..start + selection.width as usize * 4]
                        .iter()
                        .all(|&v| v == 0),
                    "row {y}"
                );
            }
        }
    }
}
