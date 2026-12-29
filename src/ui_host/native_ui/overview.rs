//! 长截图预览与裁剪。渲染、命中和拖动都使用相同的逻辑坐标。
use super::{BoxF, Fonts, UiPalette, painter};
use crate::{core::RectPx, stitch::Preview};
use tiny_skia::{FilterQuality, PixmapPaint, Transform};

#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub panel: BoxF,
    pub image: BoxF,
    pub reset: BoxF,
}

impl Layout {
    pub fn new(
        screen: (u32, u32),
        area: BoxF,
        toolbar: BoxF,
        (page_w, page_h): (u32, u32),
        live: bool,
    ) -> Option<Self> {
        const MIN_WIDTH: f32 = 84.;
        const MIN_HEIGHT: f32 = 144.;
        let (w, h) = (screen.0 as f32, screen.1 as f32);
        let max_h = (h * 0.60).min(620.);
        if page_w == 0 || page_h == 0 || max_h < MIN_HEIGHT || w < 160. {
            return None;
        }
        // 先确定可用的竖直区间，再适配长图。缩略图变长时不会突然盖住停止按钮。
        let fit = |x: f32, width: f32, mut top: f32, mut bottom: f32| -> Option<BoxF> {
            if x < toolbar.x + toolbar.width
                && x + width > toolbar.x
                && top < toolbar.y + toolbar.height
                && bottom > toolbar.y
            {
                let above = toolbar.y - 10.;
                let below = toolbar.y + toolbar.height + 10.;
                if above - top >= bottom - below {
                    bottom = above;
                } else {
                    top = below;
                }
            }
            let available = (bottom - top).min(max_h);
            if available < MIN_HEIGHT {
                return None;
            }
            let ratio = (width - 24.) / page_w as f32;
            let height = (page_h as f32 * ratio).clamp(54., available - 84.) + 84.;
            Some(BoxF {
                x,
                y: area.y.clamp(top, (bottom - height).max(top)),
                width,
                height,
            })
        };
        let left = area.x;
        let right = w - area.x - area.width;
        let beside = |on_right: bool| {
            let space = if on_right { right } else { left };
            let gap = if space >= 174. { 18. } else { 10. };
            let width = 196f32.min(space - gap * 2.);
            if width < MIN_WIDTH {
                return None;
            }
            let x = if on_right {
                area.x + area.width + gap
            } else {
                area.x - gap - width
            };
            fit(x, width, 12., h - 12.)
        };
        let wide = 196f32.min(w - 24.);
        let x = w - wide - 12.;
        let panel = beside(right >= left)
            .or_else(|| beside(right < left))
            .or_else(|| {
                let above = fit(x, wide, 12., area.y - 12.);
                let below = fit(x, wide, area.y + area.height + 12., h - 12.);
                if area.y > h - area.y - area.height {
                    above.or(below)
                } else {
                    below.or(above)
                }
            })
            // 只有停止后才允许盖住图像，实时采集不得把面板截入结果。
            .or_else(|| {
                if live {
                    None
                } else {
                    fit(x, wide, 12., h - 12.)
                }
            })?;
        let BoxF { x, width, .. } = panel;
        let height = panel.height - 84.;
        let iw = (height * page_w as f32 / page_h as f32).clamp(1., width - 24.);
        let image = BoxF {
            x: x + (width - iw) * 0.5,
            y: panel.y + 40.,
            width: iw,
            height,
        };
        let reset = BoxF {
            x: x + width - 56.,
            y: panel.y + 6.,
            width: 48.,
            height: 26.,
        };
        Some(Self {
            panel,
            image,
            reset,
        })
    }

    pub fn y(self, row: i32, height: u32) -> f32 {
        self.image.y + row as f32 / height as f32 * self.image.height
    }
    pub fn row(self, y: f64, height: u32) -> i32 {
        (((y as f32 - self.image.y) / self.image.height).clamp(0., 1.) * height as f32).round()
            as i32
    }
    pub fn follow(self) -> BoxF {
        let width = if self.panel.width >= 158. { 66. } else { 30. };
        BoxF {
            x: self.panel.x + self.panel.width - width - 7.,
            y: self.image.y + self.image.height + 9.,
            width,
            height: 26.,
        }
    }

    pub fn edge(self, point: (f64, f64), crop: RectPx, height: u32) -> Option<bool> {
        let y = point.1 as f32;
        let top = self.y(crop.y, height);
        let bottom = self.y(crop.bottom(), height);
        let dt = (y - top).abs();
        let db = (y - bottom).abs();
        if !self.panel.contains(point) || self.reset.contains(point) || dt.min(db) > 9. {
            return None;
        }
        // 即使只剩一行也能分别抓住两个手柄。
        if bottom - top < 14. && dt.max(db) <= 9. {
            Some((point.0 as f32) < self.panel.x + self.panel.width / 2.)
        } else {
            Some(dt < db)
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    hud: &crate::hud::LoadedHud,
    frame: &mut [u8],
    size: (u32, u32),
    transform: Transform,
    layout: Layout,
    page: &Preview,
    crop: RectPx,
    visible: Option<RectPx>,
    dark: bool,
    fonts: &mut Fonts,
) -> Result<(), String> {
    let b = layout.panel;
    let s = layout.image;
    let sharp = hud.is_sharp();
    let rad = |r: f32| if sharp { 0. } else { r };
    hud.draw_panel(frame, size, transform, b, rad(13.), dark, None)?;
    let mut p = painter(frame, size, transform)?;
    let graphite = hud.uses_graphite(dark);
    let pal = UiPalette::for_hud(hud, dark);
    let mint = if graphite {
        super::GRAPHITE_GREEN
    } else if sharp {
        hud.selection_border(dark)
    } else if dark {
        [107, 233, 193, 255]
    } else {
        [0, 125, 96, 255]
    };
    let live = visible.is_none();
    if live {
        p.rect(
            BoxF {
                x: b.x + 12.,
                y: b.y + 15.,
                width: 8.,
                height: 8.,
            },
            rad(4.),
            mint,
        );
        if b.width >= 138. {
            p.text(fonts, "正在拼接", b.x + 26., b.y + 10., 13., pal.ink);
        }
    } else if b.width >= 126. {
        p.text(fonts, "裁剪长图", b.x + 13., b.y + 10., 13., pal.ink);
    } else {
        p.icon(
            "crop",
            BoxF {
                x: b.x + 7.,
                y: b.y + 10.,
                width: 18.,
                height: 18.,
            },
            pal.ink,
        );
    }
    p.rect(layout.reset, rad(7.), pal.hover_bg);
    p.text(
        fonts,
        "重置",
        layout.reset.x + 11.,
        layout.reset.y + 5.,
        12.,
        mint,
    );
    p.rect(
        BoxF {
            x: b.x + 9.,
            y: s.y - 2.,
            width: b.width - 18.,
            height: s.height + 4.,
        },
        rad(5.),
        if graphite {
            [15, 16, 18, 105]
        } else {
            [10, 15, 22, 105]
        },
    );
    let thumb = &page.thumb;
    let map = Transform::from_scale(
        s.width / thumb.width() as f32,
        s.height / thumb.height() as f32,
    )
    .post_translate(s.x, s.y)
    .post_concat(transform);
    p.pm.draw_pixmap(
        0,
        0,
        thumb.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bilinear,
            ..Default::default()
        },
        map,
        None,
    );
    let foot = s.y + s.height + 13.;
    let top = layout.y(crop.y, page.height);
    let bottom = layout.y(crop.bottom(), page.height);
    for (y, h) in [(s.y, top - s.y), (bottom, s.y + s.height - bottom)] {
        if h > 0. {
            p.rect(
                BoxF {
                    x: s.x,
                    y,
                    width: s.width,
                    height: h,
                },
                0.,
                if graphite {
                    [15, 16, 18, 186]
                } else {
                    [6, 12, 21, 186]
                },
            );
        }
    }
    if let Some(v) = visible {
        let y = layout.y(v.y, page.height);
        p.border(
            BoxF {
                x: s.x,
                y,
                width: s.width,
                height: layout.y(v.bottom(), page.height) - y,
            },
            rad(2.),
            if graphite {
                hud.selection_border(dark)
            } else {
                [81, 161, 255, 255]
            },
            2.,
        );
    }
    let close = bottom - top < 14.;
    for (index, y) in [top, bottom].into_iter().enumerate() {
        p.line((b.x + 10., y), (b.x + b.width - 10., y), mint, 2.);
        let mut x = b.x + b.width / 2.;
        if close {
            x += if index == 0 { -16. } else { 16. };
        }
        let half = if close { 13. } else { 17. };
        p.rect(
            BoxF {
                x: x - half,
                y: y - 5.,
                width: 2. * half,
                height: 10.,
            },
            rad(5.),
            mint,
        );
        let ink = if graphite {
            pal.snapped_text
        } else if sharp {
            [255, 255, 255, 255]
        } else if dark {
            [21, 56, 49, 255]
        } else {
            [245, 255, 251, 255]
        };
        p.line((x - 7., y), (x + 7., y), ink, 1.6);
    }
    let fixed = live && crop.bottom() < page.height as i32;
    let label = if b.width >= 158. {
        format!("保留 {} px", crop.height)
    } else if b.width < 110. && fixed {
        crop.height.to_string()
    } else {
        format!("{} px", crop.height)
    };
    p.text(fonts, &label, b.x + 9., foot, 12., pal.ink);
    if fixed {
        let button = layout.follow();
        p.rect(button, rad(7.), pal.hover_bg);
        if b.width >= 158. {
            p.text(fonts, "跟随底部", button.x + 8., button.y + 5., 12., mint);
        } else {
            p.icon("longshot", button.centered(20.), mint);
        }
    } else if b.width >= 164. {
        p.text(fonts, "拖动裁剪", b.x + b.width - 60., foot, 11., pal.muted);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_panel_fits_available_space_and_avoids_the_toolbar() {
        let screen = (1280, 800);
        let bounds = |x, y, width, height| BoxF {
            x,
            y,
            width,
            height,
        };
        let toolbar = bounds(100., 710., 1080., 64.);
        let overlaps = |a: BoxF, b: BoxF| {
            a.x < b.x + b.width
                && b.x < a.x + a.width
                && a.y < b.y + b.height
                && b.y < a.y + a.height
        };
        for area in [
            bounds(48., 52., 800., 630.),
            bounds(320., 80., 930., 610.),
            bounds(12., 24., 1158., 660.),
            bounds(0., 190., 1280., 500.),
            bounds(8., 0., 1260., 400.),
        ] {
            for h in [100, 800, 8000, 40000] {
                let layout = Layout::new(screen, area, toolbar, (800, h), true).unwrap();
                let p = layout.panel;
                assert!(!overlaps(p, area) && !overlaps(p, toolbar));
                assert!(p.x >= 0. && p.y >= 0. && p.x + p.width <= 1280. && p.y + p.height <= 800.);
                for b in [layout.image, layout.reset, layout.follow()] {
                    assert!(
                        b.x >= p.x
                            && b.y >= p.y
                            && b.x + b.width <= p.x + p.width
                            && b.y + b.height <= p.y + p.height
                    );
                }
            }
        }
        let full = bounds(0., 0., 1280., 800.);
        assert!(Layout::new(screen, full, toolbar, (1280, 2500), true).is_none());
        assert!(Layout::new(screen, full, toolbar, (1280, 2500), false).is_some());
    }
}
