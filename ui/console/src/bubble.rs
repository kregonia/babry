//! 工作台通用气泡。传入锚点、数值标签和可选样张，使用窗口内现有绘制缓冲。
use crate::design::PreviewStyle;
use gpui::{
    App, Bounds, BoxShadow, FontWeight, PathBuilder, Pixels, Point, RenderImage, Size, Window,
    fill, point, px, rgb, size,
};
use std::sync::Arc;

// 留出两侧内边距、样张上方间距和独立数值行；布局使用逻辑像素。
const PAD: f32 = 12.;
const FOOTER: f32 = 34.;
const MARGIN: f32 = 8.;
const OFFSET: f32 = 18.;
const TIP: f32 = 7.;
// 软件图集还承载整窗的文字与图标，单张动态图最多占其 6 MiB 的四分之一。
const SAMPLE_PIXELS: f32 = 384. * 1024.;

#[derive(Clone, Copy)]
pub struct Anchor {
    pub point: Point<Pixels>,
    pub placement: Placement,
}

#[derive(Clone, Copy)]
pub enum Placement {
    Auto,
    /// 下方有正在操作的控件，限制样张高度，避免气泡翻到下方。
    Above,
    /// 下方放不下时，退回上方并留出控件高度。
    PreferBelow {
        reserve_above: Pixels,
    },
}

impl Anchor {
    pub fn available(self, view: Size<Pixels>, scale: f32) -> (u32, u32) {
        let above = self.point.y;
        let below = view.height - self.point.y;
        let room = match self.placement {
            Placement::Auto => above.max(below),
            Placement::Above => above,
            Placement::PreferBelow { reserve_above } => (above - reserve_above).max(below),
        };
        let width = (f32::from(view.width) - 2. * (MARGIN + PAD)).max(0.) * scale;
        let height = (f32::from(room) - OFFSET - MARGIN - PAD - FOOTER).max(0.) * scale;
        (width as u32, height as u32)
    }
}

struct PreviewLayout {
    body: Bounds<Pixels>,
    tip: Point<Pixels>,
    above: bool,
}

impl PreviewLayout {
    fn new(view: Size<Pixels>, anchor: Anchor, content: Size<Pixels>) -> Self {
        let thumb = anchor.point;
        let width = content.width + px(PAD * 2.);
        let height = content.height + px(PAD + FOOTER);
        let left = (thumb.x - width * 0.5).clamp(
            px(MARGIN),
            (view.width - width - px(MARGIN)).max(px(MARGIN)),
        );
        let space = height + px(OFFSET + MARGIN);
        let (above, reserve) = match anchor.placement {
            Placement::Auto => (thumb.y >= space, px(0.)),
            Placement::Above => (true, px(0.)),
            Placement::PreferBelow { reserve_above } => {
                (view.height - thumb.y < space, reserve_above)
            }
        };
        let top = if above {
            thumb.y - height - px(OFFSET) - reserve
        } else {
            thumb.y + px(OFFSET)
        };
        let body = Bounds::new(point(left, top), size(width, height));
        let tip = point(
            thumb.x,
            if above {
                body.bottom() + px(TIP)
            } else {
                top - px(TIP)
            },
        );
        Self { body, tip, above }
    }
}

/// 原大样张，使用不透明 RGBA 物理像素。
pub struct Sample {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub partial: bool,
}

impl Sample {
    /// 仅对实际需要绘制的区域应用预算，避免超宽窗口反而降低预览高度。
    /// 这里裁剪画布，标注本身始终保持原比例。
    pub fn bounded_size(width: u32, height: u32) -> (u32, u32) {
        let (w, h) = (width as f32, height as f32);
        let factor = (SAMPLE_PIXELS / (w * h).max(1.)).sqrt().min(1.);
        ((w * factor) as u32, (h * factor) as u32)
    }
}

pub struct Picture {
    pub image: Arc<RenderImage>,
    size: Size<Pixels>,
    partial: bool,
}

impl Picture {
    pub fn from_sample(mut sample: Sample, scale: f32) -> Option<Self> {
        // 编辑器合成输出为 RGBA，GPUI RenderImage 要求 BGRA。
        for p in sample.rgba.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        let pixels = image::RgbaImage::from_raw(sample.width, sample.height, sample.rgba)?;
        Some(Self {
            image: Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
            size: size(
                px(sample.width as f32 / scale),
                px(sample.height as f32 / scale),
            ),
            partial: sample.partial,
        })
    }
}

/// 可单独展示数值的窗口内浮层，不需要知道参数来自哪种控件。
pub struct PreviewBubble<'a> {
    pub label: String,
    pub picture: Option<&'a Picture>,
    pub style: PreviewStyle,
}

impl PreviewBubble<'_> {
    pub fn paint(self, anchor: Anchor, w: &mut Window, cx: &mut App) -> bool {
        let style = self.style;
        let mut run = w.text_style().to_run(0);
        run.font.weight = FontWeight::SEMIBOLD;
        run.color = rgb(style.label).into();
        let shape = |s: String, w: &Window| {
            let mut run = run.clone();
            run.len = s.len();
            w.text_system().shape_line(s.into(), px(13.), &[run], None)
        };
        let text = shape(
            if self.picture.is_some_and(|p| p.partial) {
                format!("{} · 原大局部", self.label)
            } else {
                self.label
            },
            w,
        );
        let mut content = self.picture.map(|p| p.size).unwrap_or_default();
        content.width = content.width.max(text.width + px(24.)).max(px(148.));
        let layout = PreviewLayout::new(w.viewport_size(), anchor, content);
        let b = layout.body;
        let center_x = b.center().x;
        let (edge, sign) = if layout.above {
            (b.bottom(), -1.)
        } else {
            (b.top(), 1.)
        };
        let base = anchor
            .point
            .x
            .clamp(b.left() + px(16.), b.right() - px(16.));
        // 指示角与卡片共用填色和细描边。先绘制外缘，再用内层覆盖连接处。
        let tip = |inset: f32| {
            let mut path = PathBuilder::fill();
            let half = px(8. - inset);
            path.add_polygon(
                &[
                    point(base - half, edge + px(sign * 1.5)),
                    point(base + half, edge + px(sign * 1.5)),
                    layout.tip + point(px(0.), px(sign * inset)),
                ],
                true,
            );
            path.build()
        };
        w.paint_shadows(
            b,
            style.radius.into(),
            &[BoxShadow {
                color: style.shadow,
                offset: point(px(0.), px(2.)),
                blur_radius: if style.radius == px(0.) {
                    px(0.)
                } else {
                    px(6.)
                },
                spread_radius: px(0.),
            }],
        );

        w.paint_quad(
            fill(b, rgb(style.surface))
                .corner_radii(style.radius)
                .border_widths(px(1.))
                .border_color(rgb(style.outline)),
        );
        if let Ok(path) = tip(0.) {
            w.paint_path(path, rgb(style.outline));
        }
        if let Ok(path) = tip(1.5) {
            w.paint_path(path, rgb(style.surface));
        }
        let mut ok = true;
        if let Some(p) = self.picture {
            let scale = w.scale_factor();
            let snap = |x: Pixels| (x * scale).round() * scale.recip();
            let origin = point(snap(center_x - p.size.width * 0.5), snap(b.top() + px(PAD)));
            // paint_image 对尺寸向上取整，避免分数缩放下浮点误差多出一列或一行。
            let image_size = p.size.map(|v| v - px(0.001));
            ok = w
                .paint_image(
                    Bounds::new(origin, image_size),
                    Default::default(),
                    p.image.clone(),
                    0,
                    false,
                )
                .is_ok();
            if !ok {
                let error_line = shape("样张暂不可用".into(), w);
                let _ = error_line.paint(
                    point(center_x - error_line.width * 0.5, b.center().y - px(22.)),
                    px(20.),
                    w,
                    cx,
                );
            }
        }
        let _ = text.paint(
            point(center_x - text.width * 0.5, b.bottom() - px(30.)),
            px(22.),
            w,
            cx,
        );
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_and_partial_samples_fit_at_window_edges_without_rescaling() {
        for (width, height) in [(520., 350.), (650., 580.), (730., 486.), (3840., 2160.)] {
            let view = size(px(width), px(height));
            for scale in [1., 1.25, 1.5, 2.] {
                for x in [32., width / 2., width - 32.] {
                    for y in [60., height / 2., height - 50.] {
                        for reserve_above in [px(0.), px(36.)] {
                            let anchor = Anchor {
                                point: point(px(x), px(y)),
                                placement: if reserve_above == px(0.) {
                                    Placement::Auto
                                } else {
                                    Placement::PreferBelow { reserve_above }
                                },
                            };
                            let (w, h) = anchor.available(view, scale);
                            let (w, h) = Sample::bounded_size(w, h);
                            assert!(w * h <= SAMPLE_PIXELS as u32);
                            for content in [
                                size(px(148.), px(68.)),
                                size(px(w as f32 / scale), px(h as f32 / scale)),
                            ] {
                                let layout = PreviewLayout::new(view, anchor, content);
                                let b = layout.body;
                                assert!(
                                    b.left() >= px(MARGIN - 0.01) && b.top() >= px(MARGIN - 0.01)
                                );
                                assert!(b.right() <= px(width - MARGIN + 0.01));
                                assert!(b.bottom() <= px(height - MARGIN + 0.01));
                                assert_eq!(layout.tip.x, px(x));
                                if layout.above {
                                    assert!(layout.tip.y + reserve_above < px(y));
                                } else {
                                    assert!(layout.tip.y > px(y));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_wider_window_cannot_shorten_a_sample_that_already_fits() {
        let anchor = Anchor {
            point: point(px(380.), px(304.)),
            placement: Placement::Auto,
        };
        for width in [730., 1920., 3000.] {
            let (w, h) = anchor.available(size(px(width), px(560.)), 1.);
            assert_eq!(Sample::bounded_size(w.min(272), h.min(196)), (272, 196));
        }
    }

    #[test]
    fn repeated_stepper_clicks_keep_the_buttons_visible() {
        let view = size(px(730.), px(486.));
        let mut anchor = Anchor {
            point: point(px(680.), px(304.)),
            placement: Placement::Auto,
        };
        let content = size(px(148.), px(68.));
        assert!(PreviewLayout::new(view, anchor, content).above);
        anchor.placement = Placement::PreferBelow {
            reserve_above: px(36.),
        };
        assert!(!PreviewLayout::new(view, anchor, content).above);
    }

    #[test]
    fn range_changes_keep_the_bubble_above_the_slider_even_when_scrolled() {
        for (width, height, y) in [(730., 486., 304.), (520., 350., 141.)] {
            let view = size(px(width), px(height));
            let anchor = Anchor {
                point: point(px(width - 41.), px(y)),
                placement: Placement::Above,
            };
            for scale in [1., 1.25, 1.5, 2.] {
                let (_, max_height) = anchor.available(view, scale);
                for h in [79.0_f32, 1024.] {
                    let content = size(px(155.), px(h.min(max_height as f32 / scale)));
                    let layout = PreviewLayout::new(view, anchor, content);
                    assert!(layout.above && layout.tip.y < anchor.point.y);
                    assert!(layout.body.top() >= px(MARGIN - 0.01));
                }
            }
        }
    }

    #[test]
    fn picture_keeps_physical_size_and_uses_gpui_color_order() {
        let sample = Sample {
            width: 1,
            height: 1,
            rgba: vec![36, 120, 210, 255],
            partial: true,
        };
        let p = Picture::from_sample(sample, 1.25).unwrap();
        assert_eq!(p.image.as_bytes(0).unwrap(), &[210, 120, 36, 255]);
        assert_eq!(p.size.width, px(0.8));
        assert!(p.partial);
    }
}
