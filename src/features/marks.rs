//! 标注命令与 tiny-skia 光栅化。
//!
//! 显示瓦片和导出使用同一个 `render_layer`：标注先画到透明图层，再叠加到截图上。
//! 橡皮擦清除图层像素以露出原图；马赛克/模糊读取“原图 + 之前的标注”后写回图层。
use crate::{core::RectPx, font::Fonts, shm_image::ShmImage};
use std::collections::VecDeque;
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder, Pattern,
    Pixmap, PixmapMut, PixmapPaint, PixmapRef, Rect, SpreadMode, Stroke, Transform,
};

pub const PEN: u8 = 1;
pub const RECTANGLE: u8 = 2;
pub const LINE: u8 = 4;
pub const ARROW: u8 = 5;
pub const HIGHLIGHTER: u8 = 7;
pub const MOSAIC: u8 = 8;
pub const BLUR: u8 = 9;
pub const TEXT: u8 = 10;
pub const NUMBER: u8 = 11;
pub const ERASER: u8 = 12;
pub const SQUARE: u8 = 13;
pub const CIRCLE: u8 = 14;
/// 仅用于显示的选中框（不会进入标注历史或导出）：`x1..y2` 为未旋转的框，
/// 按 `angle` 绕框中心旋转，带四角缩放点和顶部旋转手柄。
pub const FRAME: u8 = 15;
pub const MOSAIC_RECT: u8 = 16;
pub const MOSAIC_SQUARE: u8 = 17;
pub const MOSAIC_CIRCLE: u8 = 18;
pub const MOSAIC_ELLIPSE: u8 = 19;
pub const BLUR_RECT: u8 = 20;
pub const BLUR_SQUARE: u8 = 21;
pub const BLUR_CIRCLE: u8 = 22;
pub const BLUR_ELLIPSE: u8 = 23;

/// 一条标注。坐标与尺寸全部使用截图物理像素。
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub kind: u8,
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub points: Vec<(f32, f32)>,
    pub color: [u8; 4],
    pub width: u32,
    pub number: u32,
    pub font_size: f32,
    pub text: String,
    pub text_width: f32,
    /// 文字排版后的实际宽高，由编辑器用同一套字体测量后写入。
    pub extent: (f32, f32),
    pub strength: u32,
    /// 绕 `center()` 的旋转角（弧度）。只有矩形、方形、圆形、椭圆、文字和序号使用；
    /// 线条和笔迹旋转时直接改写坐标，角度保持为 0。
    pub angle: f32,
    /// 拖拽绘制效果形状时显示临时辅助边框，松手提交后关闭。
    pub preview: bool,
}

impl Mark {
    pub fn new(kind: u8, x: f32, y: f32, color: [u8; 4], width: u32) -> Self {
        Self {
            kind,
            x1: x,
            y1: y,
            x2: x,
            y2: y,
            points: if is_brush(kind) {
                vec![(x, y)]
            } else {
                Vec::new()
            },
            color,
            width: width.clamp(1, 4096),
            number: 1,
            font_size: 24.0,
            text: String::new(),
            text_width: f32::INFINITY,
            extent: (0.0, 0.0),
            strength: 8,
            angle: 0.0,
            preview: false,
        }
    }

    pub fn update(&mut self, x: f32, y: f32) {
        self.x2 = x;
        self.y2 = y;
        if is_brush(self.kind)
            && self
                .points
                .last()
                .is_none_or(|p| (p.0 - x).hypot(p.1 - y) >= 0.5)
        {
            self.points.push((x, y));
        }
    }

    pub(crate) fn stroke_width(&self) -> f32 {
        if self.kind == HIGHLIGHTER {
            self.width.saturating_mul(3).clamp(6, 4096) as f32
        } else {
            self.width.max(1) as f32
        }
    }

    /// 方形和圆形以起点为锚，边长取拖动的较短边。
    fn shape_end(&self) -> (f32, f32) {
        if matches!(
            self.kind,
            SQUARE | CIRCLE | MOSAIC_SQUARE | MOSAIC_CIRCLE | BLUR_SQUARE | BLUR_CIRCLE
        ) {
            let dx = self.x2 - self.x1;
            let dy = self.y2 - self.y1;
            let side = dx.abs().min(dy.abs());
            (self.x1 + side.copysign(dx), self.y1 + side.copysign(dy))
        } else {
            (self.x2, self.y2)
        }
    }

    /// 标注可能改变的物理像素范围（未裁剪到截图）；旋转后取四角的外接矩形。
    pub fn bounds(&self) -> Option<RectPx> {
        let raw = self.raw_bounds()?;
        if self.angle == 0.0 {
            return Some(raw);
        }
        let (cx, cy) = self.center();
        let (sin, cos) = self.angle.sin_cos();
        let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (x, y) in [
            (raw.x, raw.y),
            (raw.right(), raw.y),
            (raw.x, raw.bottom()),
            (raw.right(), raw.bottom()),
        ] {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let (x, y) = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
            l = l.min(x);
            t = t.min(y);
            r = r.max(x);
            b = b.max(y);
        }
        let (x, y) = (l.floor() as i32 - 1, t.floor() as i32 - 1);
        let (r, b) = (r.ceil() as i32 + 1, b.ceil() as i32 + 1);
        Some(RectPx::new(
            x,
            y,
            (r - x).max(1) as u32,
            (b - y).max(1) as u32,
        ))
    }

    fn raw_bounds(&self) -> Option<RectPx> {
        let (left, top, right, bottom, pad) = match self.kind {
            k if is_brush(k) => {
                let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                for &(x, y) in &self.points {
                    l = l.min(x);
                    t = t.min(y);
                    r = r.max(x);
                    b = b.max(y);
                }
                (l, t, r, b, self.stroke_width() / 2.0 + 2.0)
            }
            NUMBER => {
                let radius = number_radius(self);
                (self.x1, self.y1, self.x1, self.y1, radius + 2.0)
            }
            // 选中框：外侧描边、角点和旋转手柄都在框外，`width` 为手柄外伸长度。
            FRAME => (
                self.x1,
                self.y1 - self.width as f32,
                self.x2,
                self.y2,
                self.font_size + 2.0,
            ),
            TEXT => (
                self.x1,
                self.y1,
                self.x1 + self.extent.0,
                self.y1 + self.extent.1,
                self.font_size * 0.25 + 2.0,
            ),
            LINE | ARROW => (
                self.x1.min(self.x2),
                self.y1.min(self.y2),
                self.x1.max(self.x2),
                self.y1.max(self.y2),
                if self.kind == ARROW {
                    arrow_head(self.width) + 2.0
                } else {
                    self.width.max(1) as f32 / 2.0 + 2.0
                },
            ),
            _ => {
                let end = self.shape_end();
                (
                    self.x1.min(end.0),
                    self.y1.min(end.1),
                    self.x1.max(end.0),
                    self.y1.max(end.1),
                    2.0,
                )
            }
        };
        if left > right || top > bottom {
            return None;
        }
        let x = (left - pad).floor() as i32;
        let y = (top - pad).floor() as i32;
        let r = (right + pad).ceil() as i32;
        let b = (bottom + pad).ceil() as i32;
        Some(RectPx::new(
            x,
            y,
            (r - x).max(1) as u32,
            (b - y).max(1) as u32,
        ))
    }
}

impl Mark {
    /// 可被重新选中并拖动的标注：图形、线条、文字、序号和画笔笔迹。
    /// 橡皮擦与马赛克/模糊依赖下方像素，移动后语义不清，不参与选择。
    pub fn movable(&self) -> bool {
        !matches!(self.kind, ERASER | MOSAIC | BLUR | FRAME)
            && !(self.kind == TEXT && self.text.trim().is_empty())
    }

    /// 整体平移标注，保留内容与样式。
    pub fn translate(&mut self, dx: f32, dy: f32) {
        self.x1 += dx;
        self.y1 += dy;
        self.x2 += dx;
        self.y2 += dy;
        for point in &mut self.points {
            point.0 += dx;
            point.1 += dy;
        }
    }

    /// 未旋转、不含线宽的几何框 `(左, 上, 右, 下)`；缩放和旋转都以它的中心为基准。
    pub fn geometry(&self) -> (f32, f32, f32, f32) {
        match self.kind {
            k if is_brush(k) => {
                let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                for &(x, y) in &self.points {
                    l = l.min(x);
                    t = t.min(y);
                    r = r.max(x);
                    b = b.max(y);
                }
                if l > r {
                    (self.x1, self.y1, self.x1, self.y1)
                } else {
                    (l, t, r, b)
                }
            }
            NUMBER => {
                let radius = number_radius(self);
                (
                    self.x1 - radius,
                    self.y1 - radius,
                    self.x1 + radius,
                    self.y1 + radius,
                )
            }
            TEXT => (
                self.x1,
                self.y1,
                self.x1 + self.extent.0,
                self.y1 + self.extent.1,
            ),
            _ => {
                let end = self.shape_end();
                (
                    self.x1.min(end.0),
                    self.y1.min(end.1),
                    self.x1.max(end.0),
                    self.y1.max(end.1),
                )
            }
        }
    }

    pub fn center(&self) -> (f32, f32) {
        let (l, t, r, b) = self.geometry();
        ((l + r) / 2.0, (t + b) / 2.0)
    }

    /// 线条和笔迹的旋转直接改写坐标；其余标注记录角度，绘制时旋转。
    fn bakes_rotation(&self) -> bool {
        matches!(self.kind, LINE | ARROW) || is_brush(self.kind)
    }

    /// 以 `center` 为中心等比缩放。线宽保持不变，文字和序号的字号随之缩放。
    pub fn scale_about(&mut self, factor: f32, center: (f32, f32)) {
        let f = |v: f32, c: f32| c + (v - c) * factor;
        self.x1 = f(self.x1, center.0);
        self.y1 = f(self.y1, center.1);
        self.x2 = f(self.x2, center.0);
        self.y2 = f(self.y2, center.1);
        for point in &mut self.points {
            *point = (f(point.0, center.0), f(point.1, center.1));
        }
        if matches!(self.kind, TEXT | NUMBER) {
            self.font_size *= factor;
            self.extent = (self.extent.0 * factor, self.extent.1 * factor);
            if self.text_width.is_finite() {
                self.text_width *= factor;
            }
        }
    }

    /// 绕 `center` 旋转 `delta` 弧度。
    pub fn rotate_about(&mut self, delta: f32, center: (f32, f32)) {
        if !self.bakes_rotation() {
            // 角度绕自身中心生效；中心不同时先把自身中心转到新位置。
            let own = self.center();
            let moved = rotate_point(own, delta, center);
            self.translate(moved.0 - own.0, moved.1 - own.1);
            self.angle = normalize_angle(self.angle + delta);
            return;
        }
        let r = |p: (f32, f32)| rotate_point(p, delta, center);
        (self.x1, self.y1) = r((self.x1, self.y1));
        (self.x2, self.y2) = r((self.x2, self.y2));
        for point in &mut self.points {
            *point = r(*point);
        }
    }

    /// 绘制时附加的旋转（绕自身中心）。
    fn rotation(&self, transform: Transform) -> Transform {
        if self.angle == 0.0 {
            return transform;
        }
        let (cx, cy) = self.center();
        transform.pre_concat(Transform::from_rotate_at(self.angle.to_degrees(), cx, cy))
    }

    /// 物理坐标 `(x, y)` 是否落在标注上；`tolerance` 为额外的命中容差。
    /// 线条和笔迹按到路径的距离判断，图形、文字和序号按外接范围判断。
    pub fn hit(&self, x: f32, y: f32, tolerance: f32) -> bool {
        if !self.movable() {
            return false;
        }
        // 旋转过的标注：把指针反向转回标注自身的坐标系再判断。
        let (x, y) = if self.angle == 0.0 {
            (x, y)
        } else {
            rotate_point((x, y), -self.angle, self.center())
        };
        match self.kind {
            LINE | ARROW => {
                let reach = self.width.max(1) as f32 / 2.0 + tolerance;
                segment_distance((x, y), (self.x1, self.y1), (self.x2, self.y2)) <= reach
            }
            k if is_brush(k) => {
                let reach = self.stroke_width() / 2.0 + tolerance;
                match self.points.as_slice() {
                    [] => false,
                    [p] => (p.0 - x).hypot(p.1 - y) <= reach,
                    points => points
                        .windows(2)
                        .any(|w| segment_distance((x, y), w[0], w[1]) <= reach),
                }
            }
            MOSAIC_CIRCLE | MOSAIC_ELLIPSE | BLUR_CIRCLE | BLUR_ELLIPSE => {
                let (l, t, r, b) = self.geometry();
                let (cx, cy) = ((l + r) * 0.5, (t + b) * 0.5);
                let (rx, ry) = ((r - l) * 0.5 + tolerance, (b - t) * 0.5 + tolerance);
                rx > 0.0 && ry > 0.0 && ((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2) <= 1.0
            }
            _ => self.raw_bounds().is_some_and(|b| {
                let t = tolerance;
                x >= b.x as f32 - t
                    && y >= b.y as f32 - t
                    && x <= b.right() as f32 + t
                    && y <= b.bottom() as f32 + t
            }),
        }
    }

    /// 绘图工具下的命中测试：空心图形（矩形/方形/圆形）只命中边框，
    /// 便于在框内继续绘制新图形；其余标注与 `hit` 相同。
    pub fn hit_border(&self, x: f32, y: f32, tolerance: f32) -> bool {
        if !self.movable() {
            return false;
        }
        let (x, y) = if self.angle == 0.0 {
            (x, y)
        } else {
            rotate_point((x, y), -self.angle, self.center())
        };
        match self.kind {
            RECTANGLE | SQUARE => {
                let (l, t, r, b) = self.geometry();
                let w = self.width.max(1) as f32;
                if x < l - tolerance
                    || x > r + tolerance
                    || y < t - tolerance
                    || y > b + tolerance
                {
                    return false;
                }
                let (il, ir) = (l + w + tolerance, r - w - tolerance);
                let (it, ib) = (t + w + tolerance, b - w - tolerance);
                !(il < ir && it < ib && x > il && x < ir && y > it && y < ib)
            }
            CIRCLE => {
                let (l, t, r, b) = self.geometry();
                let (cx, cy) = ((l + r) * 0.5, (t + b) * 0.5);
                let (rx, ry) = ((r - l) * 0.5, (b - t) * 0.5);
                let w = self.width.max(1) as f32;
                let (orx, ory) = (rx + tolerance, ry + tolerance);
                if orx <= 0.0
                    || ory <= 0.0
                    || ((x - cx) / orx).powi(2) + ((y - cy) / ory).powi(2) > 1.0
                {
                    return false;
                }
                let (irx, iry) = (rx - w - tolerance, ry - w - tolerance);
                !(irx > 0.0
                    && iry > 0.0
                    && ((x - cx) / irx).powi(2) + ((y - cy) / iry).powi(2) < 1.0)
            }
            _ => self.hit(x, y, tolerance),
        }
    }
}

pub fn rotate_point(p: (f32, f32), angle: f32, center: (f32, f32)) -> (f32, f32) {
    let (sin, cos) = angle.sin_cos();
    let (dx, dy) = (p.0 - center.0, p.1 - center.1);
    (
        center.0 + dx * cos - dy * sin,
        center.1 + dx * sin + dy * cos,
    )
}

fn normalize_angle(angle: f32) -> f32 {
    let turn = std::f32::consts::TAU;
    let a = angle.rem_euclid(turn);
    if a > turn / 2.0 { a - turn } else { a }
}

fn segment_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx * dx + dy * dy;
    let t = if len <= f32::EPSILON {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len).clamp(0.0, 1.0)
    };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// 箭头头部长度：随线宽增长，细线也保持清晰可见。
fn arrow_head(width: u32) -> f32 {
    (width.max(1) as f32 * 4.0).max(14.0)
}

pub fn is_brush(kind: u8) -> bool {
    matches!(kind, PEN | HIGHLIGHTER | MOSAIC | BLUR | ERASER)
}

fn number_radius(mark: &Mark) -> f32 {
    let size = mark.font_size.max(1.0);
    let digits = mark.number.to_string().len() as f32;
    (size * 0.7).max(size * (digits * 0.32 + 0.25))
}

pub fn intersect(a: RectPx, b: RectPx) -> Option<RectPx> {
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let right = a.right().min(b.right());
    let bottom = a.bottom().min(b.bottom());
    (right > left && bottom > top)
        .then(|| RectPx::new(left, top, (right - left) as u32, (bottom - top) as u32))
}

pub fn union(a: Option<RectPx>, b: RectPx) -> RectPx {
    let Some(a) = a else { return b };
    let left = a.x.min(b.x);
    let top = a.y.min(b.y);
    let right = a.right().max(b.right());
    let bottom = a.bottom().max(b.bottom());
    RectPx::new(left, top, (right - left) as u32, (bottom - top) as u32)
}

fn paint(color: [u8; 4]) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color[0], color[1], color[2], color[3]);
    paint.anti_alias = true;
    paint
}

fn brush_path(points: &[(f32, f32)], width: f32) -> Option<(Path, bool)> {
    let mut builder = PathBuilder::new();
    match points {
        [] => return None,
        [(x, y)] => {
            builder.push_circle(*x, *y, (width / 2.0).max(0.5));
            return builder.finish().map(|path| (path, true));
        }
        [first, rest @ ..] => {
            builder.move_to(first.0, first.1);
            for point in rest {
                builder.line_to(point.0, point.1);
            }
        }
    }
    builder.finish().map(|path| (path, false))
}

fn round_stroke(width: f32) -> Stroke {
    Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

pub(crate) fn highlight_color(mut color: [u8; 4]) -> [u8; 4] {
    color[3] = ((u16::from(color[3]) * 96 + 127) / 255) as u8;
    color
}

fn draw_mark(target: &mut PixmapMut<'_>, origin: (i32, i32), mark: &Mark, fonts: &mut Fonts) {
    let transform = Transform::from_translate(-origin.0 as f32, -origin.1 as f32);
    match mark.kind {
        PEN | HIGHLIGHTER | ERASER => {
            let width = mark.stroke_width();
            let Some((path, dot)) = brush_path(&mark.points, width) else {
                return;
            };
            let mut paint = if mark.kind == HIGHLIGHTER {
                paint(highlight_color(mark.color))
            } else {
                paint(mark.color)
            };
            if mark.kind == ERASER {
                paint.blend_mode = BlendMode::Clear;
            }
            if dot {
                target.fill_path(&path, &paint, FillRule::Winding, transform, None);
            } else {
                target.stroke_path(&path, &paint, &round_stroke(width), transform, None);
            }
        }
        RECTANGLE | SQUARE | CIRCLE => draw_shape(target, mark, mark.rotation(transform)),
        LINE | ARROW => draw_line(target, mark, transform),
        NUMBER => draw_number(target, mark, mark.rotation(transform), fonts),
        FRAME => draw_frame(target, mark, mark.rotation(transform)),
        TEXT => {
            let transform = mark.rotation(transform);
            let paint = paint(mark.color);
            fonts.text(
                &mark.text,
                mark.x1,
                mark.y1,
                mark.font_size,
                mark.text_width,
                |path| target.fill_path(path, &paint, FillRule::Winding, transform, None),
            );
        }
        _ => {}
    }
}

/// 在透明图层上渲染；先反向推导采样邻域，再正向回放一次。叠加效果时不再为每一笔
/// 递归重绘整个前缀。选区边缘、瓦片边界、PNG 条带均使用这套顺序与采样规则。
pub fn render_layer(
    target: &mut PixmapMut<'_>,
    origin: (i32, i32),
    marks: &[Mark],
    source: &ShmImage,
    fonts: &mut Fonts,
) -> Result<(), String> {
    let area = RectPx::new(origin.0, origin.1, target.width(), target.height());
    if !marks.iter().any(|m| is_effect(m.kind)) {
        for mark in marks.iter().filter(|m| touches(m, area)) {
            draw_mark(target, origin, mark, fonts);
        }
        return Ok(());
    }
    let image = RectPx::new(0, 0, source.width(), source.height());
    let mut needed = area;
    let mut largest_sample = 0;
    let mut plan = Vec::new();
    for mark in marks.iter().rev() {
        let Some(hit) = mark.bounds().and_then(|b| intersect(b, needed)) else {
            continue;
        };
        let sample = if is_effect(mark.kind) {
            let Some(sample) = intersect(effect_input(mark, hit), image) else {
                continue;
            };
            needed = union(Some(needed), sample);
            largest_sample = largest_sample.max(rgba_bytes(sample));
            Some(sample)
        } else {
            None
        };
        plan.push((mark, sample));
    }
    // 极端的多层长图可能把采样范围扩展到页面之外。拒绝超预算的输出，不能悄悄漏掉隐私标注。
    let expanded = if needed == area {
        0
    } else {
        rgba_bytes(needed)
    };
    if expanded + largest_sample > 24 * 1024 * 1024 {
        return Err("重叠效果的采样范围超过内存预算，请撤销部分模糊或马赛克".into());
    }
    if needed == area {
        replay(target, needed, plan, source, fonts)
    } else {
        let mut work = Pixmap::new(needed.width, needed.height).ok_or("无法分配效果图层")?;
        replay(&mut work.as_mut(), needed, plan, source, fonts)?;
        copy_region(target, area, work.as_ref(), needed, area);
        Ok(())
    }
}

fn rgba_bytes(rect: RectPx) -> u64 {
    u64::from(rect.width) * u64::from(rect.height) * 4
}

fn replay(
    target: &mut PixmapMut<'_>,
    area: RectPx,
    plan: Vec<(&Mark, Option<RectPx>)>,
    source: &ShmImage,
    fonts: &mut Fonts,
) -> Result<(), String> {
    let origin = (area.x, area.y);
    for (mark, sample) in plan.into_iter().rev() {
        if let Some(sample) = sample {
            let mut local = read_region(source, sample).ok_or("无法分配效果采样缓冲")?;
            local.draw_pixmap(
                area.x - sample.x,
                area.y - sample.y,
                target.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
            apply_filter(&mut local, sample, mark);
            draw_effect(target, origin, mark, &local, sample);
        } else {
            draw_mark(target, origin, mark, fonts);
        }
    }
    Ok(())
}

/// `part` 已裁剪到源和目标范围；复制预乘 RGBA，不把同一片抗锯齿边缘合成两次。
fn copy_region(
    target: &mut PixmapMut<'_>,
    dest: RectPx,
    source: PixmapRef<'_>,
    src: RectPx,
    part: RectPx,
) {
    let row = part.width as usize * 4;
    let stride = src.width as usize * 4;
    let dest_stride = dest.width as usize * 4;
    let src_offset = (part.y - src.y) as usize * stride + (part.x - src.x) as usize * 4;
    let dest_offset = (part.y - dest.y) as usize * dest_stride + (part.x - dest.x) as usize * 4;
    for y in 0..part.height as usize {
        let from = src_offset + y * stride;
        let to = dest_offset + y * dest_stride;
        target.data_mut()[to..to + row].copy_from_slice(&source.data()[from..from + row]);
    }
}

/// 将已复制的像素从待绘制区域去掉。各个余块互不重叠。
fn subtract(rect: RectPx, hit: RectPx, out: &mut Vec<RectPx>) {
    for (l, t, r, b) in [
        (rect.x, rect.y, rect.right(), hit.y),
        (rect.x, hit.bottom(), rect.right(), rect.bottom()),
        (rect.x, hit.y, hit.x, hit.bottom()),
        (hit.right(), hit.y, rect.right(), hit.bottom()),
    ] {
        if l < r && t < b {
            out.push(RectPx::new(l, t, (r - l) as u32, (b - t) as u32));
        }
    }
}

fn touches(mark: &Mark, area: RectPx) -> bool {
    mark.bounds().and_then(|b| intersect(b, area)).is_some()
}

/// 每个编辑会话只保留有限的局部快照。追加笔画时可以继续在旧快照上回放；
/// 移动、旋转、撤销等改变历史前缀的操作用 epoch 作废快照。不缓存正在拖动的路径。
const PREVIEW_BYTES: usize = 6 * 1024 * 1024;
struct LayerTile {
    area: RectPx,
    count: usize,
    layer: Pixmap,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct FilterKey {
    sample: RectPx,
    count: usize,
    kind: u8,
    strength: u32,
}
struct FilterTile {
    key: FilterKey,
    filtered: Pixmap,
}

#[derive(Default)]
pub struct PreviewCache {
    epoch: Option<u64>,
    layers: VecDeque<LayerTile>,
    filters: VecDeque<FilterTile>,
    layer_bytes: usize,
    filter_bytes: usize,
}

impl PreviewCache {
    pub fn prepare(&mut self, epoch: u64) {
        if self.epoch != Some(epoch) {
            *self = Self {
                epoch: Some(epoch),
                ..Self::default()
            };
        }
    }

    pub fn render_layer(
        &mut self,
        target: &mut PixmapMut<'_>,
        origin: (i32, i32),
        stable: &[Mark],
        overlay: &[Mark],
        source: &ShmImage,
        fonts: &mut Fonts,
    ) -> Result<(), String> {
        let area = RectPx::new(origin.0, origin.1, target.width(), target.height());
        let needs_cache = stable.iter().chain(overlay).any(|m| is_effect(m.kind));
        if !needs_cache {
            for mark in stable.iter().chain(overlay).filter(|m| touches(m, area)) {
                draw_mark(target, origin, mark, fonts);
            }
            return Ok(());
        }
        let found = self
            .layers
            .iter()
            .position(|c| c.area == area && c.count <= stable.len());
        let tile = found.and_then(|i| self.layers.remove(i));
        // 调用点在帧开始时已同步 epoch；遇到脏区时只复用仍在历史中的前缀。
        let tile = if let Some(mut tile) = tile {
            self.layer_bytes -= tile.layer.data().len();
            let tail = &stable[tile.count..];
            // 大部分瓦片上次使用后只增加了一笔。即使期间多画了几笔，只需重放真正经过本块的笔迹。
            for (i, mark) in tail.iter().enumerate() {
                self.draw_top(
                    &mut tile.layer.as_mut(),
                    area,
                    mark,
                    &stable[..tile.count + i],
                    source,
                    fonts,
                )?;
            }
            tile.count = stable.len();
            tile
        } else {
            let mut layer = Pixmap::new(area.width, area.height).ok_or("无法分配标注瓦片")?;
            render_layer(&mut layer.as_mut(), origin, stable, source, fonts)?;
            LayerTile {
                area,
                count: stable.len(),
                layer,
            }
        };
        target.data_mut().copy_from_slice(tile.layer.data());
        let bytes = tile.layer.data().len();
        if bytes <= PREVIEW_BYTES / 2 {
            while self.layer_bytes + bytes > PREVIEW_BYTES / 2 {
                self.layer_bytes -= self.layers.pop_front().unwrap().layer.data().len();
            }
            self.layer_bytes += bytes;
            self.layers.push_back(tile);
        }
        // 实际效果笔刷至多一条、排在 OCR 与选中框之前；后两者只是显示用装饰。
        debug_assert!(overlay.iter().skip(1).all(|m| !is_effect(m.kind)));
        for mark in overlay {
            self.draw_top(target, area, mark, stable, source, fonts)?;
        }
        Ok(())
    }

    fn draw_top(
        &mut self,
        target: &mut PixmapMut<'_>,
        area: RectPx,
        mark: &Mark,
        before: &[Mark],
        source: &ShmImage,
        fonts: &mut Fonts,
    ) -> Result<(), String> {
        if !touches(mark, area) {
            return Ok(());
        }
        let origin = (area.x, area.y);
        if !is_effect(mark.kind) {
            draw_mark(target, origin, mark, fonts);
            return Ok(());
        }
        let image = RectPx::new(0, 0, source.width(), source.height());
        // 以瓦片边界（而非笔迹包围盒）确定采样，笔尖前进时同一块只更新路径遮罩。
        let Some(sample) = intersect(effect_input(mark, area), image) else {
            return Ok(());
        };
        let key = FilterKey {
            sample,
            count: before.len(),
            kind: u8::from(is_blur(mark.kind)),
            strength: mark.strength,
        };
        let tile = if let Some(i) = self.filters.iter().position(|f| f.key == key) {
            let tile = self.filters.remove(i).unwrap();
            self.filter_bytes -= tile.filtered.data().len();
            tile
        } else {
            let mut filtered =
                self.sample_history(sample, target.as_ref(), area, before, source, fonts)?;
            apply_filter(&mut filtered, sample, mark);
            FilterTile { key, filtered }
        };
        draw_effect(target, origin, mark, &tile.filtered, sample);
        let bytes = tile.filtered.data().len();
        if bytes <= PREVIEW_BYTES / 2 {
            while self.filter_bytes + bytes > PREVIEW_BYTES / 2 {
                self.filter_bytes -= self.filters.pop_front().unwrap().filtered.data().len();
            }
            self.filter_bytes += bytes;
            self.filters.push_back(tile);
        }
        Ok(())
    }

    /// 当前瓦片里的旧笔迹已渲染完。滤镜只须从相邻瓦片读取一圈采样数据，
    /// 缓存没有覆盖的那部分才回放历史。不为取邻域而重复重绘整个瓦片。
    fn sample_history(
        &self,
        sample: RectPx,
        current: PixmapRef<'_>,
        area: RectPx,
        before: &[Mark],
        source: &ShmImage,
        fonts: &mut Fonts,
    ) -> Result<Pixmap, String> {
        let mut base = read_region(source, sample).ok_or("无法分配效果采样缓冲")?;
        if before.is_empty() {
            return Ok(base);
        }
        let mut patch = Pixmap::new(sample.width, sample.height).ok_or("无法分配效果图层")?;
        let mut gaps = Vec::with_capacity(8);
        let mut remaining = Vec::with_capacity(8);
        if let Some(hit) = intersect(sample, area) {
            copy_region(&mut patch.as_mut(), sample, current, area, hit);
            subtract(sample, hit, &mut gaps);
        } else {
            gaps.push(sample);
        }
        for tile in self.layers.iter().rev() {
            if gaps.is_empty() {
                break;
            }
            let Some(added) = before.get(tile.count..) else {
                continue;
            };
            if intersect(tile.area, sample).is_none() {
                continue;
            }
            for gap in gaps.drain(..) {
                if let Some(hit) = intersect(gap, tile.area)
                    && !added.iter().any(|m| touches(m, hit))
                {
                    copy_region(
                        &mut patch.as_mut(),
                        sample,
                        tile.layer.as_ref(),
                        tile.area,
                        hit,
                    );
                    subtract(gap, hit, &mut remaining);
                } else {
                    remaining.push(gap);
                }
            }
            std::mem::swap(&mut gaps, &mut remaining);
        }
        for gap in gaps {
            if before.iter().any(|m| touches(m, gap)) {
                let mut tile = Pixmap::new(gap.width, gap.height).ok_or("无法分配效果邻域")?;
                render_layer(&mut tile.as_mut(), (gap.x, gap.y), before, source, fonts)?;
                copy_region(&mut patch.as_mut(), sample, tile.as_ref(), gap, gap);
            }
        }
        base.draw_pixmap(
            0,
            0,
            patch.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        Ok(base)
    }
}

/// 选中框：白底蓝线的细框、四角方形缩放点、顶边中点向外的旋转手柄。
fn draw_frame(target: &mut PixmapMut<'_>, mark: &Mark, transform: Transform) {
    let (l, t, r, b) = (mark.x1, mark.y1, mark.x2, mark.y2);
    let half = mark.font_size;
    let unit = (half / 5.0).max(1.0);
    let blue = paint([10, 132, 255, 255]);
    let white = paint([255, 255, 255, 255]);
    let stroke = |width: f32| Stroke {
        width,
        ..Stroke::default()
    };
    let top_mid = ((l + r) / 2.0, t);
    let knob = (top_mid.0, t - mark.width as f32);
    let mut lines = PathBuilder::new();
    if let Some(rect) = Rect::from_ltrb(l, t, r.max(l + 1.0), b.max(t + 1.0)) {
        lines.push_rect(rect);
    }
    lines.move_to(top_mid.0, top_mid.1);
    lines.line_to(knob.0, knob.1);
    if let Some(path) = lines.finish() {
        target.stroke_path(&path, &white, &stroke(unit * 3.0), transform, None);
        target.stroke_path(&path, &blue, &stroke(unit * 1.5), transform, None);
    }
    let mut handles = PathBuilder::new();
    for (x, y) in [(l, t), (r, t), (l, b), (r, b)] {
        if let Some(rect) = Rect::from_xywh(x - half, y - half, half * 2.0, half * 2.0) {
            handles.push_rect(rect);
        }
    }
    handles.push_circle(knob.0, knob.1, half * 1.1);
    if let Some(path) = handles.finish() {
        target.fill_path(&path, &white, FillRule::Winding, transform, None);
        target.stroke_path(&path, &blue, &stroke(unit * 1.5), transform, None);
    }
}

fn draw_shape(target: &mut PixmapMut<'_>, mark: &Mark, transform: Transform) {
    let end = mark.shape_end();
    let (left, right) = (mark.x1.min(end.0), mark.x1.max(end.0));
    let (top, bottom) = (mark.y1.min(end.1), mark.y1.max(end.1));
    if right - left < 1.0 && bottom - top < 1.0 {
        return;
    }
    let width = mark.width.max(1) as f32;
    let paint = paint(mark.color);
    // 线宽向内生长，与旧版逐层内缩的矩形边框一致。
    let half = width / 2.0;
    if right - left <= width || bottom - top <= width {
        if let Some(rect) = Rect::from_ltrb(left, top, right.max(left + 1.0), bottom.max(top + 1.0))
        {
            let path = if mark.kind == CIRCLE {
                PathBuilder::from_oval(rect)
            } else {
                Some(PathBuilder::from_rect(rect))
            };
            if let Some(path) = path {
                target.fill_path(&path, &paint, FillRule::Winding, transform, None);
            }
        }
        return;
    }
    let Some(rect) = Rect::from_ltrb(left + half, top + half, right - half, bottom - half) else {
        return;
    };
    let path = if mark.kind == CIRCLE {
        PathBuilder::from_oval(rect)
    } else {
        Some(PathBuilder::from_rect(rect))
    };
    if let Some(path) = path {
        let stroke = Stroke {
            width,
            line_join: LineJoin::Miter,
            ..Stroke::default()
        };
        target.stroke_path(&path, &paint, &stroke, transform, None);
    }
}

/// 直线圆头；箭头的线身止于箭头底边，头部为实心三角形。
fn draw_line(target: &mut PixmapMut<'_>, mark: &Mark, transform: Transform) {
    let (dx, dy) = (mark.x2 - mark.x1, mark.y2 - mark.y1);
    let length = dx.hypot(dy);
    if length < 1.0 {
        return;
    }
    let width = mark.width.max(1) as f32;
    let paint = paint(mark.color);
    let (ux, uy) = (dx / length, dy / length);
    let head = if mark.kind == ARROW {
        arrow_head(mark.width).min(length)
    } else {
        0.0
    };
    // 箭头头部较宽，线身缩回一点避免圆头从三角形两侧露出。
    let shaft = (length - head * 0.8).max(0.0);
    if shaft > 0.0 {
        let mut builder = PathBuilder::new();
        builder.move_to(mark.x1, mark.y1);
        builder.line_to(mark.x1 + ux * shaft, mark.y1 + uy * shaft);
        if let Some(path) = builder.finish() {
            let stroke = Stroke {
                width,
                line_cap: if head > 0.0 {
                    LineCap::Butt
                } else {
                    LineCap::Round
                },
                ..Stroke::default()
            };
            target.stroke_path(&path, &paint, &stroke, transform, None);
        }
    }
    if head > 0.0 {
        let half = (head * 0.5).max(width * 1.5);
        let (bx, by) = (mark.x2 - ux * head, mark.y2 - uy * head);
        let mut builder = PathBuilder::new();
        builder.move_to(mark.x2, mark.y2);
        builder.line_to(bx - uy * half, by + ux * half);
        builder.line_to(bx + uy * half, by - ux * half);
        builder.close();
        if let Some(path) = builder.finish() {
            target.fill_path(&path, &paint, FillRule::Winding, transform, None);
        }
    }
}

fn draw_number(target: &mut PixmapMut<'_>, mark: &Mark, transform: Transform, fonts: &mut Fonts) {
    let radius = number_radius(mark);
    let mut builder = PathBuilder::new();
    builder.push_circle(mark.x1, mark.y1, radius);
    if let Some(circle) = builder.finish() {
        target.fill_path(
            &circle,
            &paint(mark.color),
            FillRule::Winding,
            transform,
            None,
        );
    }
    // 深色圆底使用白字，浅色圆底使用深字。
    let light = u32::from(mark.color[0]) * 299
        + u32::from(mark.color[1]) * 587
        + u32::from(mark.color[2]) * 114;
    let ink = if light > 160_000 {
        [20, 25, 35, mark.color[3]]
    } else {
        [255, 255, 255, mark.color[3]]
    };
    let text = mark.number.to_string();
    let size = mark.font_size.max(1.0);
    // 先测量真实墨迹边界，再按圆心居中，避免字体升部造成偏移。
    let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    fonts.text(&text, 0.0, 0.0, size, f32::INFINITY, |path| {
        let bounds = path.bounds();
        l = l.min(bounds.left());
        t = t.min(bounds.top());
        r = r.max(bounds.right());
        b = b.max(bounds.bottom());
    });
    if l > r {
        return;
    }
    let paint = paint(ink);
    fonts.text(
        &text,
        mark.x1 - (l + r) / 2.0,
        mark.y1 - (t + b) / 2.0,
        size,
        f32::INFINITY,
        |path| target.fill_path(path, &paint, FillRule::Winding, transform, None),
    );
}

/// 读取截图并叠加 `marks`，得到某个区域的最终像素（预乘 RGBA）。
pub fn composited(
    region: RectPx,
    marks: &[Mark],
    source: &ShmImage,
    fonts: &mut Fonts,
) -> Result<Pixmap, String> {
    let mut base = read_region(source, region).ok_or("无法分配效果采样缓冲")?;
    if marks
        .iter()
        .any(|mark| mark.bounds().and_then(|b| intersect(b, region)).is_some())
    {
        let mut layer = Pixmap::new(region.width, region.height).ok_or("无法分配效果图层")?;
        render_layer(
            &mut layer.as_mut(),
            (region.x, region.y),
            marks,
            source,
            fonts,
        )?;
        base.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    Ok(base)
}

fn blur_sigma(mark: &Mark) -> f32 {
    (mark.strength.clamp(1, 20) as f32 / 2.0).clamp(0.5, 10.0)
}

fn mosaic_block(mark: &Mark) -> i32 {
    mark.strength.clamp(2, 64) as i32
}

fn read_region(source: &ShmImage, region: RectPx) -> Option<Pixmap> {
    let mut base = Pixmap::new(region.width, region.height)?;
    for (y, line) in base
        .data_mut()
        .chunks_exact_mut(region.width as usize * 4)
        .enumerate()
    {
        source.read_row(region.x, region.y + y as i32, line);
    }
    Some(base)
}

pub fn is_effect_shape(kind: u8) -> bool {
    matches!(
        kind,
        MOSAIC_RECT
            | MOSAIC_SQUARE
            | MOSAIC_CIRCLE
            | MOSAIC_ELLIPSE
            | BLUR_RECT
            | BLUR_SQUARE
            | BLUR_CIRCLE
            | BLUR_ELLIPSE
    )
}

pub fn is_blur(kind: u8) -> bool {
    matches!(
        kind,
        BLUR | BLUR_RECT | BLUR_SQUARE | BLUR_CIRCLE | BLUR_ELLIPSE
    )
}

pub fn is_mosaic(kind: u8) -> bool {
    matches!(
        kind,
        MOSAIC | MOSAIC_RECT | MOSAIC_SQUARE | MOSAIC_CIRCLE | MOSAIC_ELLIPSE
    )
}

pub fn is_effect(kind: u8) -> bool {
    matches!(kind, MOSAIC | BLUR) || is_effect_shape(kind)
}

/// 马赛克网格以原图为基准；与绘制目标的边界无关。高斯需要额外的采样邻域。
fn effect_input(mark: &Mark, needed: RectPx) -> RectPx {
    if is_blur(mark.kind) {
        let margin = (blur_sigma(mark) * 3.0).ceil() as i32 + 3;
        RectPx::new(
            needed.x - margin,
            needed.y - margin,
            needed.width + margin as u32 * 2,
            needed.height + margin as u32 * 2,
        )
    } else {
        let block = mosaic_block(mark);
        let left = needed.x.div_euclid(block) * block;
        let top = needed.y.div_euclid(block) * block;
        let right = (needed.right() + block - 1).div_euclid(block) * block;
        let bottom = (needed.bottom() + block - 1).div_euclid(block) * block;
        RectPx::new(left, top, (right - left) as u32, (bottom - top) as u32)
    }
}

pub(crate) fn effect_dependency(mark: &Mark) -> Option<RectPx> {
    is_effect(mark.kind)
        .then(|| mark.bounds().map(|b| effect_input(mark, b)))
        .flatten()
}

fn apply_filter(pixels: &mut Pixmap, region: RectPx, mark: &Mark) {
    if is_blur(mark.kind) {
        gaussian(pixels, blur_sigma(mark));
    } else {
        pixelate(pixels, (region.x, region.y), mosaic_block(mark));
    }
}

fn draw_effect(
    target: &mut PixmapMut<'_>,
    origin: (i32, i32),
    mark: &Mark,
    local: &Pixmap,
    region: RectPx,
) {
    let mut paint = Paint {
        shader: Pattern::new(
            local.as_ref(),
            SpreadMode::Pad,
            FilterQuality::Nearest,
            1.0,
            Transform::from_translate(region.x as f32, region.y as f32),
        ),
        anti_alias: true,
        ..Paint::default()
    };
    paint.blend_mode = BlendMode::Source;
    let transform = Transform::from_translate(-origin.0 as f32, -origin.1 as f32);

    if is_effect_shape(mark.kind) {
        let end = mark.shape_end();
        let (left, right) = (mark.x1.min(end.0), mark.x1.max(end.0));
        let (top, bottom) = (mark.y1.min(end.1), mark.y1.max(end.1));
        if right - left < 1.0 || bottom - top < 1.0 {
            return;
        }
        let Some(rect) = Rect::from_ltrb(left, top, right, bottom) else {
            return;
        };
        let is_oval = matches!(
            mark.kind,
            MOSAIC_CIRCLE | MOSAIC_ELLIPSE | BLUR_CIRCLE | BLUR_ELLIPSE
        );
        let Some(mut path) = (if is_oval {
            PathBuilder::from_oval(rect)
        } else {
            Some(PathBuilder::from_rect(rect))
        }) else {
            return;
        };
        if mark.angle != 0.0 {
            let (cx, cy) = mark.center();
            let Some(rotated) =
                path.transform(Transform::from_rotate_at(mark.angle.to_degrees(), cx, cy))
            else {
                return;
            };
            path = rotated;
        }
        target.fill_path(&path, &paint, FillRule::Winding, transform, None);
        if mark.preview {
            let mut outline = Paint::default();
            outline.set_color_rgba8(90, 175, 255, 210);
            outline.anti_alias = true;
            outline.blend_mode = BlendMode::SourceOver;
            let stroke = Stroke {
                width: 1.5,
                line_join: LineJoin::Miter,
                ..Stroke::default()
            };
            target.stroke_path(&path, &outline, &stroke, transform, None);
        }
        return;
    }

    let width = mark.stroke_width();
    let Some((path, dot)) = brush_path(&mark.points, width) else {
        return;
    };
    if dot {
        target.fill_path(&path, &paint, FillRule::Winding, transform, None);
    } else {
        target.stroke_path(&path, &paint, &round_stroke(width), transform, None);
    }
}

fn pixelate(pixmap: &mut Pixmap, origin: (i32, i32), block: i32) {
    let (width, height) = (pixmap.width() as i32, pixmap.height() as i32);
    let data = pixmap.data_mut();
    // origin 已按 block 对齐（或位于截图边缘），局部网格即全局网格。
    let start_x = origin.0.rem_euclid(block);
    let start_y = origin.1.rem_euclid(block);
    let mut top = -start_y;
    while top < height {
        let mut left = -start_x;
        while left < width {
            let (x0, y0) = (left.max(0), top.max(0));
            let (x1, y1) = ((left + block).min(width), (top + block).min(height));
            let mut sum = [0u32; 4];
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * width + x) as usize * 4;
                    for channel in 0..4 {
                        sum[channel] += u32::from(data[i + channel]);
                    }
                }
            }
            let count = ((x1 - x0) * (y1 - y0)).max(1) as u32;
            let average = sum.map(|value| (value / count) as u8);
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * width + x) as usize * 4;
                    data[i..i + 4].copy_from_slice(&average);
                }
            }
            left += block;
        }
        top += block;
    }
}

/// 三次盒式模糊逼近高斯模糊，边缘按区域边界延伸。
fn gaussian(pixmap: &mut Pixmap, sigma: f32) {
    let (width, height) = (pixmap.width() as usize, pixmap.height() as usize);
    let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    let mut lower = ideal.floor() as usize;
    if lower.is_multiple_of(2) {
        lower = lower.saturating_sub(1);
    }
    let upper = lower + 2;
    let m = ((12.0 * sigma * sigma - 3.0 * (lower * lower) as f32 - 12.0 * lower as f32 - 9.0)
        / (-4.0 * lower as f32 - 4.0))
        .round() as usize;
    let data = pixmap.data_mut();
    let mut scratch = vec![0u8; width * 4];
    let mut vert_out = vec![0u8; width * height * 4];
    let mut col_sums = vec![[0u32; 4]; width];
    for pass in 0..3 {
        let size = if pass < m { lower } else { upper };
        let radius = size / 2;
        if radius == 0 {
            continue;
        }
        for y in 0..height {
            box_line(data, y * width * 4, 4, width, radius, &mut scratch);
        }
        box_vertical(data, width, height, radius, &mut vert_out, &mut col_sums);
    }
}

fn box_vertical(
    data: &mut [u8],
    width: usize,
    height: usize,
    radius: usize,
    out: &mut [u8],
    col_sums: &mut [[u32; 4]],
) {
    if width == 0 || height == 0 {
        return;
    }
    let window = (radius * 2 + 1) as u32;
    let reciprocal = (1u32 << 20).div_ceil(window);
    let row_len = width * 4;
    let max_y = height as isize - 1;
    col_sums.fill([0u32; 4]);
    for dy in -(radius as isize)..=(radius as isize) {
        let sy = dy.clamp(0, max_y) as usize;
        let row = &data[sy * row_len..(sy + 1) * row_len];
        for (sum, px) in col_sums.iter_mut().zip(row.chunks_exact(4)) {
            sum[0] += u32::from(px[0]);
            sum[1] += u32::from(px[1]);
            sum[2] += u32::from(px[2]);
            sum[3] += u32::from(px[3]);
        }
    }
    for y in 0..height {
        let dst_row = &mut out[y * row_len..(y + 1) * row_len];
        for (dst, sum) in dst_row.chunks_exact_mut(4).zip(col_sums.iter()) {
            dst[0] = (((sum[0] + window / 2) * reciprocal) >> 20) as u8;
            dst[1] = (((sum[1] + window / 2) * reciprocal) >> 20) as u8;
            dst[2] = (((sum[2] + window / 2) * reciprocal) >> 20) as u8;
            dst[3] = (((sum[3] + window / 2) * reciprocal) >> 20) as u8;
        }
        if y + 1 < height {
            let add_y = (y as isize + radius as isize + 1).clamp(0, max_y) as usize;
            let rem_y = (y as isize - radius as isize).clamp(0, max_y) as usize;
            let add_row = &data[add_y * row_len..(add_y + 1) * row_len];
            let rem_row = &data[rem_y * row_len..(rem_y + 1) * row_len];
            for ((sum, add_px), rem_px) in col_sums
                .iter_mut()
                .zip(add_row.chunks_exact(4))
                .zip(rem_row.chunks_exact(4))
            {
                for c in 0..4 {
                    sum[c] = sum[c] + u32::from(add_px[c]) - u32::from(rem_px[c]);
                }
            }
        }
    }
    data.copy_from_slice(out);
}

fn box_line(
    data: &mut [u8],
    start: usize,
    step: usize,
    len: usize,
    radius: usize,
    scratch: &mut [u8],
) {
    if len == 0 {
        return;
    }
    let at = |i: isize| start + (i.clamp(0, len as isize - 1) as usize) * step;
    let window = (radius * 2 + 1) as u32;
    // window <= 21。20 位倒数在这一范围对全部 8-bit 像素和的舍入结果与整数除法一致。
    let reciprocal = (1u32 << 20).div_ceil(window);
    let mut sum = [0u32; 4];
    for i in -(radius as isize)..=(radius as isize) {
        let p = at(i);
        for c in 0..4 {
            sum[c] += u32::from(data[p + c]);
        }
    }
    for i in 0..len {
        for c in 0..4 {
            scratch[i * 4 + c] = (((sum[c] + window / 2) * reciprocal) >> 20) as u8;
        }
        let add = at(i as isize + radius as isize + 1);
        let remove = at(i as isize - radius as isize);
        for c in 0..4 {
            sum[c] = sum[c] + u32::from(data[add + c]) - u32::from(data[remove + c]);
        }
    }
    for i in 0..len {
        let p = start + i * step;
        data[p..p + 4].copy_from_slice(&scratch[i * 4..i * 4 + 4]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::{PixelSize, RgbaPixels};

    fn source(width: u32, height: u32) -> ShmImage {
        let mut bytes = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let v = if (x / 4 + y / 4) % 2 == 0 { 230 } else { 20 };
                bytes.extend([v, v, v, 255]);
            }
        }
        ShmImage::from_rgba(
            &RgbaPixels::from_rgba(PixelSize::new(width, height).unwrap(), bytes).unwrap(),
        )
        .unwrap()
    }

    fn layer(marks: &[Mark], src: &ShmImage, origin: (i32, i32), size: (u32, u32)) -> Pixmap {
        let mut pixmap = Pixmap::new(size.0, size.1).unwrap();
        render_layer(&mut pixmap.as_mut(), origin, marks, src, &mut Fonts::new()).unwrap();
        pixmap
    }

    #[test]
    fn pen_and_eraser_follow_history_order() {
        let src = source(64, 64);
        let mut pen = Mark::new(PEN, 4.0, 32.0, [255, 0, 0, 255], 6);
        pen.update(60.0, 32.0);
        let mut eraser = Mark::new(ERASER, 32.0, 10.0, [0, 0, 0, 255], 12);
        eraser.update(32.0, 54.0);
        let drawn = layer(&[pen.clone()], &src, (0, 0), (64, 64));
        assert!(drawn.pixel(10, 32).unwrap().alpha() == 255);
        let erased = layer(&[pen, eraser], &src, (0, 0), (64, 64));
        assert_eq!(erased.pixel(32, 32).unwrap().alpha(), 0);
        assert_eq!(erased.pixel(10, 32).unwrap().alpha(), 255);
    }

    #[test]
    fn tiles_and_full_layer_render_identical_effects() {
        let src = source(96, 64);
        let mut blur = Mark::new(BLUR, 10.0, 30.0, [0, 0, 0, 255], 20);
        blur.strength = 6;
        blur.update(86.0, 34.0);
        let mut mosaic = Mark::new(MOSAIC, 10.0, 10.0, [0, 0, 0, 255], 16);
        mosaic.update(80.0, 50.0);
        let marks = [blur, mosaic];
        let full = composited(RectPx::new(0, 0, 96, 64), &marks, &src, &mut Fonts::new()).unwrap();
        for (x, y) in [(0, 0), (40, 0), (0, 24), (40, 24)] {
            let tile =
                composited(RectPx::new(x, y, 56, 40), &marks, &src, &mut Fonts::new()).unwrap();
            let (mut mismatched, mut worst) = (0, 0);
            for ty in 0..40 {
                for tx in 0..56 {
                    let a = tile.pixel(tx, ty).unwrap();
                    let b = full.pixel(x as u32 + tx, y as u32 + ty).unwrap();
                    let diff = a
                        .red()
                        .abs_diff(b.red())
                        .max(a.green().abs_diff(b.green()))
                        .max(a.blue().abs_diff(b.blue()))
                        .max(a.alpha().abs_diff(b.alpha()));
                    mismatched += usize::from(diff > 2);
                    worst = worst.max(diff);
                }
            }
            // 被裁剪路径的抗锯齿边缘允许少量舍入差异；效果内容本身必须一致。
            assert!(mismatched * 100 < 56 * 40, "tile ({x},{y}) {mismatched}");
            assert!(worst <= 48, "tile ({x},{y}) worst {worst}");
        }
    }

    #[test]
    fn cached_effect_tiles_follow_history_edits_and_eraser() {
        let src = source(192, 128);
        let mut fonts = Fonts::new();
        let mut cache = PreviewCache::default();
        let mut history = Vec::new();
        let mut pen = Mark::new(PEN, 15., 48., [255, 0, 0, 255], 10);
        pen.update(177., 48.);
        history.push(pen);
        let compare =
            |cache: &mut PreviewCache, fonts: &mut Fonts, stable: &[Mark], pending: &[Mark]| {
                let all: Vec<_> = stable.iter().chain(pending).cloned().collect();
                for origin in [(0, 0), (64, 0), (0, 64), (64, 64), (128, 0), (128, 64)] {
                    let mut tile = Pixmap::new(64, 64).unwrap();
                    cache
                        .render_layer(&mut tile.as_mut(), origin, stable, pending, &src, fonts)
                        .unwrap();
                    let cold = layer(&all, &src, origin, (64, 64));
                    let different = tile
                        .pixels()
                        .iter()
                        .zip(cold.pixels())
                        .filter(|(a, b)| {
                            a.alpha().abs_diff(b.alpha()) > 2
                                || a.red().abs_diff(b.red()) > 2
                                || a.green().abs_diff(b.green()) > 2
                                || a.blue().abs_diff(b.blue()) > 2
                        })
                        .count();
                    // 裁剪锯齿误差只允许出现在很少的边缘像素上。
                    assert!(different < 41, "tile {origin:?}: {different} pixels differ");
                }
            };
        cache.prepare(0);
        for (i, kind) in [MOSAIC, BLUR, MOSAIC, BLUR].into_iter().enumerate() {
            let y = 35. + i as f32 * 9.;
            let mut effect = Mark::new(kind, 8., y, [0; 4], 26);
            effect.update(110., y + 7.);
            compare(
                &mut cache,
                &mut fonts,
                &history,
                std::slice::from_ref(&effect),
            );
            effect.update(185., y + 7.);
            history.push(effect);
            compare(&mut cache, &mut fonts, &history, &[]);
        }
        let mut eraser = Mark::new(ERASER, 60., 10., [0; 4], 18);
        eraser.update(60., 110.);
        compare(
            &mut cache,
            &mut fonts,
            &history,
            std::slice::from_ref(&eraser),
        );
        history[0].translate(0., 12.);
        cache.prepare(1);
        compare(&mut cache, &mut fonts, &history, &[]);
        history.pop();
        cache.prepare(2);
        compare(&mut cache, &mut fonts, &history, &[]);
    }

    #[test]
    fn blur_reciprocal_preserves_integer_rounding() {
        for window in (1_u32..=21).step_by(2) {
            let reciprocal = (1_u32 << 20).div_ceil(window);
            for sum in 0..=255 * window {
                let n = sum + window / 2;
                assert_eq!((n * reciprocal) >> 20, n / window);
            }
        }
    }

    #[test]
    fn shapes_keep_their_interior_transparent() {
        let src = source(64, 64);
        let mut rect = Mark::new(RECTANGLE, 8.0, 8.0, [0, 0, 255, 255], 4);
        rect.update(56.0, 40.0);
        let mut circle = Mark::new(CIRCLE, 8.0, 8.0, [0, 255, 0, 255], 2);
        circle.update(40.0, 60.0);
        let pixmap = layer(&[rect, circle], &src, (0, 0), (64, 64));
        assert_eq!(pixmap.pixel(9, 20).unwrap().alpha(), 255);
        assert_eq!(pixmap.pixel(30, 30).unwrap().alpha(), 0);
        assert!(pixmap.pixel(24, 9).unwrap().green() > 0);
    }

    #[test]
    fn arrow_draws_shaft_and_filled_head() {
        let src = source(80, 40);
        let mut arrow = Mark::new(ARROW, 6.0, 20.0, [255, 0, 0, 255], 3);
        arrow.update(74.0, 20.0);
        let pixmap = layer(&[arrow.clone()], &src, (0, 0), (80, 40));
        assert_eq!(pixmap.pixel(30, 20).unwrap().alpha(), 255, "线身");
        // 头部比线身宽：距中线 4 像素处仍有颜色，线身同位置没有。
        assert!(pixmap.pixel(63, 24).unwrap().alpha() > 200, "箭头头部");
        assert_eq!(pixmap.pixel(30, 24).unwrap().alpha(), 0);
        let bounds = arrow.bounds().unwrap();
        assert!(bounds.y <= 20 - 7 && bounds.bottom() >= 20 + 7);
        let mut line = Mark::new(LINE, 6.0, 20.0, [0, 0, 255, 255], 3);
        line.update(74.0, 20.0);
        let pixmap = layer(&[line], &src, (0, 0), (80, 40));
        assert_eq!(pixmap.pixel(73, 20).unwrap().alpha(), 255);
        assert_eq!(pixmap.pixel(63, 24).unwrap().alpha(), 0);
    }

    #[test]
    fn hit_testing_follows_shape_and_translate_moves_everything() {
        let mut line = Mark::new(LINE, 0.0, 0.0, [0, 0, 0, 255], 4);
        line.update(100.0, 100.0);
        assert!(line.hit(50.0, 52.0, 2.0));
        assert!(!line.hit(50.0, 70.0, 2.0));
        let mut pen = Mark::new(PEN, 10.0, 10.0, [0, 0, 0, 255], 4);
        pen.update(60.0, 10.0);
        pen.update(60.0, 60.0);
        assert!(pen.hit(60.0, 35.0, 1.0));
        assert!(!pen.hit(30.0, 35.0, 1.0));
        let mut rect = Mark::new(RECTANGLE, 10.0, 10.0, [0, 0, 0, 255], 2);
        rect.update(40.0, 30.0);
        assert!(rect.hit(25.0, 20.0, 0.0), "图形内部也可以选中");
        let mut eraser = Mark::new(ERASER, 0.0, 0.0, [0, 0, 0, 255], 10);
        eraser.update(10.0, 10.0);
        assert!(!eraser.hit(5.0, 5.0, 2.0));
        pen.translate(5.0, -3.0);
        assert_eq!(pen.points, vec![(15.0, 7.0), (65.0, 7.0), (65.0, 57.0)]);
        assert_eq!((pen.x1, pen.y1, pen.x2, pen.y2), (15.0, 7.0, 65.0, 57.0));
    }

    #[test]
    fn rotated_rectangle_renders_hits_and_bounds_follow_angle() {
        let src = source(120, 120);
        // 80×20 的横条绕中心 (60, 60) 转 90° 后变成竖条。
        let mut rect = Mark::new(RECTANGLE, 20.0, 50.0, [255, 0, 0, 255], 4);
        rect.update(100.0, 70.0);
        rect.rotate_about(std::f32::consts::FRAC_PI_2, rect.center());
        let drawn = layer(&[rect.clone()], &src, (0, 0), (120, 120));
        // 竖条的上边缘在 y≈21，原来横条的左边缘 x≈21 处不再有像素。
        assert_eq!(drawn.pixel(60, 21).unwrap().alpha(), 255);
        assert_eq!(drawn.pixel(21, 60).unwrap().alpha(), 0);
        assert!(rect.hit(60.0, 22.0, 2.0));
        assert!(!rect.hit(22.0, 60.0, 2.0));
        let b = rect.bounds().unwrap();
        assert!(
            b.x >= 45 && b.right() <= 75 && b.y <= 20 && b.bottom() >= 100,
            "{b:?}"
        );
    }

    #[test]
    fn scaling_keeps_aspect_and_lines_rotate_their_endpoints() {
        let mut rect = Mark::new(RECTANGLE, 10.0, 10.0, [255, 0, 0, 255], 4);
        rect.update(50.0, 30.0);
        rect.scale_about(2.0, rect.center());
        assert_eq!(rect.geometry(), (-10.0, 0.0, 70.0, 40.0));
        let mut text = Mark::new(TEXT, 0.0, 0.0, [0; 4], 1);
        text.font_size = 20.0;
        text.extent = (40.0, 25.0);
        text.scale_about(0.5, (0.0, 0.0));
        assert_eq!((text.font_size, text.extent), (10.0, (20.0, 12.5)));
        let mut arrow = Mark::new(ARROW, 0.0, 0.0, [255, 0, 0, 255], 4);
        arrow.update(100.0, 0.0);
        arrow.rotate_about(std::f32::consts::FRAC_PI_2, arrow.center());
        assert_eq!(arrow.angle, 0.0, "线条直接改写坐标");
        assert!((arrow.x1 - 50.0).abs() < 1e-3 && (arrow.y1 + 50.0).abs() < 1e-3);
        assert!((arrow.x2 - 50.0).abs() < 1e-3 && (arrow.y2 - 50.0).abs() < 1e-3);
    }

    #[test]
    fn box_vertical_matches_column_wise_box_line() {
        for (width, height, radius) in [(17, 13, 1), (23, 19, 3), (8, 5, 5)] {
            let orig: Vec<u8> = (0..(width * height * 4))
                .map(|i| ((i * 29 + 7) % 256) as u8)
                .collect();
            let mut fast = orig.clone();
            let mut vert_out = vec![0u8; orig.len()];
            let mut col_sums = vec![[0u32; 4]; width];
            box_vertical(&mut fast, width, height, radius, &mut vert_out, &mut col_sums);

            let mut reference = orig;
            let mut scratch = vec![0u8; height * 4];
            for x in 0..width {
                box_line(&mut reference, x * 4, width * 4, height, radius, &mut scratch);
            }
            assert_eq!(fast, reference, "mismatch for {width}x{height} r={radius}");
        }
    }

    #[test]
    fn effect_shapes_render_rotate_and_hit_test_correctly() {
        let src = source(80, 60);
        let mut fonts = Fonts::new();

        // Mosaic & blur shapes are selectable/movable while brushes are not.
        for kind in [
            MOSAIC_RECT,
            MOSAIC_SQUARE,
            MOSAIC_CIRCLE,
            MOSAIC_ELLIPSE,
            BLUR_RECT,
            BLUR_SQUARE,
            BLUR_CIRCLE,
            BLUR_ELLIPSE,
        ] {
            let m = Mark::new(kind, 10.0, 10.0, [0; 4], 4);
            assert!(m.movable());
            assert!(is_effect(kind));
            assert!(is_effect_shape(kind));
            assert!(!is_brush(kind));
        }
        assert!(!Mark::new(MOSAIC, 10.0, 10.0, [0; 4], 4).movable());
        assert!(!Mark::new(BLUR, 10.0, 10.0, [0; 4], 4).movable());

        // Oval hit test accepts interior and rejects exterior corners.
        let mut oval = Mark::new(MOSAIC_ELLIPSE, 10.0, 10.0, [0; 4], 4);
        oval.update(50.0, 30.0);
        assert!(oval.hit(30.0, 20.0, 0.0));
        assert!(!oval.hit(10.0, 10.0, 0.0));

        // Rendering mosaic ellipse fills interior pixels and keeps corners transparent.
        oval.strength = 8;
        let mut pm = Pixmap::new(80, 60).unwrap();
        render_layer(&mut pm.as_mut(), (0, 0), &[oval], &src, &mut fonts).unwrap();
        let center_a = pm.data()[(20 * 80 + 30) * 4 + 3];
        let corner_a = pm.data()[(10 * 80 + 10) * 4 + 3];
        assert!(center_a > 0);
        assert_eq!(corner_a, 0);

        // Rotated blur rectangle clips cleanly along rotated bounds.
        let mut rblur = Mark::new(BLUR_RECT, 20.0, 20.0, [0; 4], 4);
        rblur.update(60.0, 36.0);
        rblur.strength = 6;
        rblur.angle = std::f32::consts::FRAC_PI_4;
        let mut pm2 = Pixmap::new(80, 60).unwrap();
        render_layer(&mut pm2.as_mut(), (0, 0), &[rblur], &src, &mut fonts).unwrap();
        assert!(pm2.data()[(28 * 80 + 40) * 4 + 3] > 0);
        assert_eq!(pm2.data()[(2 * 80 + 2) * 4 + 3], 0);
    }

    #[test]
    fn hit_border_matches_hollow_edges_and_rejects_empty_text() {
        let mut rect = Mark::new(RECTANGLE, 10.0, 10.0, [255, 0, 0, 255], 4);
        rect.update(110.0, 70.0);
        assert!(rect.hit_border(10.0, 40.0, 4.0));
        assert!(rect.hit_border(60.0, 12.0, 4.0));
        assert!(!rect.hit_border(60.0, 40.0, 4.0));
        assert!(!rect.hit_border(2.0, 40.0, 4.0));

        // 旋转 90° 后按旋转后的边框命中。
        rect.angle = std::f32::consts::FRAC_PI_2;
        let (cx, cy) = rect.center();
        assert!(rect.hit_border(cx + 30.0, cy, 4.0));
        assert!(!rect.hit_border(cx, cy, 4.0));

        let mut square = Mark::new(SQUARE, 20.0, 20.0, [0; 4], 4);
        square.update(120.0, 80.0);
        assert!(square.hit_border(22.0, 50.0, 4.0));
        assert!(!square.hit_border(50.0, 50.0, 4.0));

        // 窄小实心框内部也命中边框。
        let mut tiny = Mark::new(RECTANGLE, 10.0, 10.0, [0; 4], 8);
        tiny.update(20.0, 20.0);
        assert!(tiny.hit_border(15.0, 15.0, 2.0));

        let mut circle = Mark::new(CIRCLE, 0.0, 0.0, [0; 4], 4);
        circle.update(100.0, 100.0);
        assert!(circle.hit_border(50.0, 2.0, 4.0));
        assert!(!circle.hit_border(50.0, 50.0, 4.0));
        assert!(!circle.hit_border(2.0, 2.0, 2.0));

        let mut text = Mark::new(TEXT, 10.0, 10.0, [0; 4], 1);
        assert!(!text.movable());
        assert!(!text.hit(10.0, 10.0, 6.0));
        text.text = "  ".into();
        assert!(!text.movable());
        text.text = "hello".into();
        text.extent = (40.0, 20.0);
        assert!(text.movable());
        assert!(text.hit_border(20.0, 20.0, 2.0));
    }
}
