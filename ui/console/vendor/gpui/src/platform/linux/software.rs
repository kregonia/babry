//! GPUI 的 Linux 软件呈现：沿用 Scene、命中树、字体和 SVG 缓存，不初始化 Vulkan。
use crate::{
    AtlasKey, AtlasTextureId, AtlasTextureKind, AtlasTile, Bounds, ContentMask, Corners,
    DevicePixels, Hsla, PlatformAtlas, Point, ScaledPixels, Size,
    color::BackgroundTag,
    platform::TileId,
    scene::{PaintOperation, Primitive, Quad, Scene},
};
use anyhow::{Result, ensure};
use parking_lot::Mutex;
use resvg::tiny_skia::{
    self as sk, FillRule, IntRect, Mask, Paint, PathBuilder, PixmapMut, Rect, Transform,
};
use std::{borrow::Cow, collections::HashMap, sync::Arc};

// 一个 glyph / SVG 一个小块。避免每个窗口先分配整张 GPU 图集。
const ATLAS_BYTES: usize = 6 * 1024 * 1024;
struct Tile {
    index: u32,
    size: Size<DevicePixels>,
    bytes: Vec<u8>,
}
#[derive(Default)]
struct Atlas {
    ids: HashMap<AtlasKey, u32>,
    tiles: HashMap<u32, Tile>,
    next: u32,
    bytes: usize,
}
#[derive(Default)]
pub(crate) struct SoftwareAtlas(Mutex<Atlas>);
impl PlatformAtlas for SoftwareAtlas {
    fn get_or_insert_with<'a>(
        &self,
        key: &AtlasKey,
        build: &mut dyn FnMut() -> Result<Option<(Size<DevicePixels>, Cow<'a, [u8]>)>>,
    ) -> Result<Option<AtlasTile>> {
        let mut atlas = self.0.lock();
        let kind = key.texture_kind();
        let tile = if let Some(id) = atlas.ids.get(key) {
            &atlas.tiles[id]
        } else {
            let Some((size, pixels)) = build()? else {
                return Ok(None);
            };
            let channels = if kind == AtlasTextureKind::Monochrome {
                1
            } else {
                4
            };
            let expected = (size.width.0.max(0) as usize)
                .checked_mul(size.height.0.max(0) as usize)
                .and_then(|n| n.checked_mul(channels));
            ensure!(
                expected == Some(pixels.len()),
                "invalid software atlas bitmap"
            );
            ensure!(
                atlas.bytes.saturating_add(pixels.len()) <= ATLAS_BYTES,
                "software atlas is full"
            );
            let index = atlas.next;
            atlas.next = index
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("software atlas ID exhausted"))?;
            atlas.bytes += pixels.len();
            atlas.ids.insert(key.clone(), index);
            atlas.tiles.entry(index).or_insert_with(|| Tile {
                index,
                size,
                bytes: pixels.into_owned(),
            })
        };
        Ok(Some(AtlasTile {
            texture_id: AtlasTextureId {
                index: tile.index,
                kind,
            },
            tile_id: TileId(tile.index),
            padding: 0,
            bounds: Bounds::new(Point::default(), tile.size),
        }))
    }
    fn remove(&self, key: &AtlasKey) {
        let mut a = self.0.lock();
        if let Some(i) = a.ids.remove(key)
            && let Some(tile) = a.tiles.remove(&i)
        {
            a.bytes -= tile.bytes.len();
        }
    }
}

#[derive(Default)]
pub(crate) struct SoftwareRenderer {
    atlas: Arc<SoftwareAtlas>,
    clip: Option<Mask>,
}
impl SoftwareRenderer {
    pub fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.atlas.clone()
    }
    /// `scale` 只改变光栅分辨率，不影响 GPUI 的逻辑布局和指针坐标。X11 可分条绘制。
    pub fn draw(&mut self, scene: &Scene, mut target: PixmapMut<'_>, scale: f32, top: u32) {
        target.fill(sk::Color::TRANSPARENT);
        let atlas = self.atlas.0.lock();
        let Some(target_rect) = IntRect::from_xywh(0, 0, target.width(), target.height()) else {
            return;
        };
        let mut p = Painter {
            target,
            target_rect,
            atlas: &atlas,
            scale,
            top: top as f32,
            mask: &mut self.clip,
            masked: None,
        };
        for op in &scene.paint_operations {
            let PaintOperation::Primitive(primitive) = op else {
                continue;
            };
            p.draw(primitive);
        }
    }
}

struct Painter<'a, 'b> {
    target: PixmapMut<'a>,
    target_rect: IntRect,
    atlas: &'b Atlas,
    scale: f32,
    top: f32,
    mask: &'b mut Option<Mask>,
    masked: Option<IntRect>,
}

fn color(h: Hsla, opacity: f32) -> sk::Color {
    let c = h.to_rgb();
    // Wayland ARGB8888 和常见 X11 TrueColor 在小端机器上都是 BGRA。
    sk::Color::from_rgba(
        c.b.clamp(0., 1.),
        c.g.clamp(0., 1.),
        c.r.clamp(0., 1.),
        (c.a * opacity).clamp(0., 1.),
    )
    .unwrap_or(sk::Color::TRANSPARENT)
}
fn rounded(path: &mut PathBuilder, r: Rect, mut radii: [f32; 4], reverse: bool) {
    let (l, t, right, b) = (r.left(), r.top(), r.right(), r.bottom());
    for v in &mut radii {
        *v = v.clamp(0., r.width().min(r.height()) * 0.5);
    }
    let [tl, tr, br, bl] = radii;
    if !reverse {
        path.move_to(l + tl, t);
        path.line_to(right - tr, t);
        path.quad_to(right, t, right, t + tr);
        path.line_to(right, b - br);
        path.quad_to(right, b, right - br, b);
        path.line_to(l + bl, b);
        path.quad_to(l, b, l, b - bl);
        path.line_to(l, t + tl);
        path.quad_to(l, t, l + tl, t);
    } else {
        path.move_to(l + tl, t);
        path.quad_to(l, t, l, t + tl);
        path.line_to(l, b - bl);
        path.quad_to(l, b, l + bl, b);
        path.line_to(right - br, b);
        path.quad_to(right, b, right, b - br);
        path.line_to(right, t + tr);
        path.quad_to(right, t, right - tr, t);
        path.line_to(l + tl, t);
    }
    path.close();
}
impl Painter<'_, '_> {
    fn rect(&self, b: Bounds<ScaledPixels>) -> Option<Rect> {
        Rect::from_xywh(
            b.origin.x.0 * self.scale,
            b.origin.y.0 * self.scale - self.top,
            b.size.width.0 * self.scale,
            b.size.height.0 * self.scale,
        )
    }
    fn corners(&self, c: Corners<ScaledPixels>) -> [f32; 4] {
        [
            c.top_left.0,
            c.top_right.0,
            c.bottom_right.0,
            c.bottom_left.0,
        ]
        .map(|x| x * self.scale)
    }
    fn clipping(&self, mask: &ContentMask<ScaledPixels>) -> Option<IntRect> {
        self.rect(mask.bounds)?
            .round_out()?
            .intersect(&self.target_rect)
    }
    fn fill(&mut self, path: &sk::Path, paint: &Paint<'_>, clip: IntRect) {
        let Some(path_rect) = path.bounds().round_out() else {
            return;
        };
        if path_rect.intersect(&clip).is_none() {
            return;
        }
        // 大多数绘制完整位于裁剪区；只有实际跨越滚动边缘的路径才需要像素遮罩。
        let clip_mask = if path_rect.intersect(&clip) == path_rect.intersect(&self.target_rect) {
            None
        } else {
            let (w, h) = (self.target.width(), self.target.height());
            let resized = self
                .mask
                .as_ref()
                .is_none_or(|m| m.width() != w || m.height() != h);
            if resized {
                *self.mask = Mask::new(w, h);
            }
            let Some(mask) = self.mask.as_mut() else {
                return;
            };
            if resized || self.masked != Some(clip) {
                mask.clear();
                for y in clip.top() as usize..clip.bottom() as usize {
                    let x = y * w as usize + clip.left() as usize;
                    mask.data_mut()[x..x + clip.width() as usize].fill(255);
                }
                self.masked = Some(clip);
            }
            Some(&*mask)
        };
        self.target.fill_path(
            path,
            paint,
            FillRule::Winding,
            Transform::identity(),
            clip_mask,
        );
    }
    fn fill_rect(&mut self, rect: Rect, paint: &Paint<'_>, clip: IntRect) {
        let Some(path_rect) = rect.round_out() else {
            return;
        };
        if path_rect.intersect(&clip).is_none() {
            return;
        }
        let clip_mask = if path_rect.intersect(&clip) == path_rect.intersect(&self.target_rect) {
            None
        } else {
            let (w, h) = (self.target.width(), self.target.height());
            let resized = self
                .mask
                .as_ref()
                .is_none_or(|m| m.width() != w || m.height() != h);
            if resized {
                *self.mask = Mask::new(w, h);
            }
            let Some(mask) = self.mask.as_mut() else {
                return;
            };
            if resized || self.masked != Some(clip) {
                mask.clear();
                for y in clip.top() as usize..clip.bottom() as usize {
                    let x = y * w as usize + clip.left() as usize;
                    mask.data_mut()[x..x + clip.width() as usize].fill(255);
                }
                self.masked = Some(clip);
            }
            Some(&*mask)
        };
        self.target
            .fill_rect(rect, paint, Transform::identity(), clip_mask);
    }
    fn solid(&mut self, b: Rect, r: [f32; 4], ink: sk::Color, clip: IntRect) {
        if ink.alpha() == 0. {
            return;
        }
        let mut p = Paint::default();
        p.set_color(ink);
        if r.iter().all(|&v| v <= 0.) {
            self.fill_rect(b, &p, clip);
            return;
        }
        let mut path = PathBuilder::new();
        rounded(&mut path, b, r, false);
        if let Some(path) = path.finish() {
            self.fill(&path, &p, clip);
        }
    }
    fn quad(&mut self, q: &Quad, clip: IntRect) {
        let Some(b) = self.rect(q.bounds) else { return };
        let r = self.corners(q.corner_radii);
        let mut p = Paint::default();
        p.set_color(color(q.background.solid, 1.));
        let sharp = r.iter().all(|&v| v <= 0.);
        let e = q.border_widths;
        let has_border =
            q.border_color.a > 0. && [e.top, e.right, e.bottom, e.left].iter().any(|x| x.0 > 0.);
        if q.background.tag == BackgroundTag::Solid && sharp {
            if !q.background.is_transparent() {
                self.fill_rect(b, &p, clip);
            }
            if !has_border {
                return;
            }
        } else {
            let mut shape = PathBuilder::new();
            rounded(&mut shape, b, r, false);
            let Some(shape) = shape.finish() else { return };
            if q.background.tag == BackgroundTag::LinearGradient {
                let a = q.background.gradient_angle_or_pattern_height.to_radians();
                let (dx, dy) = (a.sin(), -a.cos());
                let span = (dx.abs() * b.width() + dy.abs() * b.height()) / 2.;
                let (x, y) = ((b.left() + b.right()) / 2., (b.top() + b.bottom()) / 2.);
                if let Some(shader) = sk::LinearGradient::new(
                    sk::Point::from_xy(x - dx * span, y - dy * span),
                    sk::Point::from_xy(x + dx * span, y + dy * span),
                    q.background
                        .colors
                        .iter()
                        .map(|s| sk::GradientStop::new(s.percentage, color(s.color, 1.)))
                        .collect(),
                    sk::SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    p.shader = shader;
                }
            }
            if !q.background.is_transparent() {
                self.fill(&shape, &p, clip);
            }
        }
        if has_border {
            let [t, right, bot, l] =
                [e.top.0, e.right.0, e.bottom.0, e.left.0].map(|d| d * self.scale);
            let mut border = PathBuilder::new();
            rounded(&mut border, b, r, false);
            if let Some(inner) = Rect::from_ltrb(
                b.left() + l,
                b.top() + t,
                b.right() - right,
                b.bottom() - bot,
            ) {
                rounded(
                    &mut border,
                    inner,
                    [
                        r[0] - l.max(t),
                        r[1] - right.max(t),
                        r[2] - right.max(bot),
                        r[3] - l.max(bot),
                    ],
                    true,
                );
            }
            if let Some(border) = border.finish() {
                p.set_color(color(q.border_color, 1.));
                self.fill(&border, &p, clip);
            }
        }
    }
    fn draw(&mut self, primitive: &Primitive) {
        let Some(clip) = self.clipping(primitive.content_mask()) else {
            return;
        };
        match primitive {
            Primitive::Quad(q) => self.quad(q, clip),
            Primitive::Path(p) => {
                let mut builder = PathBuilder::new();
                for vertices in p.vertices.chunks_exact(3) {
                    let at = |i: usize| {
                        let pos = vertices[i].xy_position;
                        (pos.x.0 * self.scale, pos.y.0 * self.scale - self.top)
                    };
                    let (a, b, c) = (at(0), at(1), at(2));
                    let (b, c) = if (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0) < 0. {
                        (c, b)
                    } else {
                        (b, c)
                    };
                    builder.move_to(a.0, a.1);
                    builder.line_to(b.0, b.1);
                    builder.line_to(c.0, c.1);
                    builder.close();
                }
                if let Some(path) = builder.finish() {
                    let mut paint = Paint::default();
                    paint.set_color(color(p.color.solid, 1.));
                    self.fill(&path, &paint, clip);
                }
            }
            Primitive::Shadow(s) => {
                let Some(b) = self.rect(s.bounds) else { return };
                let r = self.corners(s.corner_radii);
                // 小控件阴影用三层圆角近似，不创建视口大小的离屏滤镜。
                for i in [0.75, 0.45, 0.15] {
                    let k = i * s.blur_radius.0 * self.scale;
                    if let Some(ring) = b.outset(k, k) {
                        self.solid(ring, r.map(|r| r + k), color(s.color, 0.3), clip);
                    }
                }
            }
            Primitive::Underline(u) => {
                if let Some(b) = self.rect(u.bounds) {
                    self.solid(b, [0.; 4], color(u.color, 1.), clip);
                }
            }
            Primitive::MonochromeSprite(s) => {
                if let Some(tile) = self.atlas.tiles.get(&s.tile.texture_id.index) {
                    self.sprite(s.bounds, clip, tile, Some(color(s.color, 1.)), 1.);
                }
            }
            Primitive::PolychromeSprite(s) => {
                if let Some(tile) = self.atlas.tiles.get(&s.tile.texture_id.index) {
                    self.sprite(s.bounds, clip, tile, None, s.opacity);
                }
            }
            Primitive::Surface(_) => {}
        }
    }
    fn sprite(
        &mut self,
        b: Bounds<ScaledPixels>,
        clip: IntRect,
        tile: &Tile,
        mono: Option<sk::Color>,
        opacity: f32,
    ) {
        let Some(b) = self.rect(b) else { return };
        let Some(area) = b.round_out().and_then(|b| b.intersect(&clip)) else {
            return;
        };
        let (w, h) = (tile.size.width.0 as usize, tile.size.height.0 as usize);
        if w == 0 || h == 0 {
            return;
        }
        let stride = self.target.width() as usize * 4;
        let target = self.target.data_mut();
        let byte = |v: f32| (v * 255.).round() as u32;
        for y in area.top()..area.bottom() {
            let src_y = (((y as f32 + 0.5 - b.top()) / b.height() * h as f32) as usize).min(h - 1);
            for x in area.left()..area.right() {
                let src_x =
                    (((x as f32 + 0.5 - b.left()) / b.width() * w as f32) as usize).min(w - 1);
                let i = src_y * w + src_x;
                let (rgb, a) = if let Some(ink) = mono {
                    (
                        [byte(ink.red()), byte(ink.green()), byte(ink.blue())],
                        (byte(ink.alpha()) * u32::from(tile.bytes[i]) + 127) / 255,
                    )
                } else {
                    let src = &tile.bytes[i * 4..i * 4 + 4];
                    (
                        [u32::from(src[0]), u32::from(src[1]), u32::from(src[2])],
                        (f32::from(src[3]) * opacity).round() as u32,
                    )
                };
                if a == 0 {
                    continue;
                }
                let offset = y as usize * stride + x as usize * 4;
                for (d, c) in target[offset..offset + 3].iter_mut().zip(rgb) {
                    *d = ((c * a + u32::from(*d) * (255 - a) + 127) / 255) as u8;
                }
                let d = &mut target[offset + 3];
                *d = (a + (u32::from(*d) * (255 - a) + 127) / 255) as u8;
            }
        }
    }
}
