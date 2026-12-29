//! 标注工具的气泡样张。画布和标注使用物理像素，复用编辑器与导出的合成路径。
use crate::{bubble::Sample, design::Theme, settings};
use babry::{
    config::{FontConfig, ToolsConfig},
    core::RectPx,
    font::Fonts,
    marks::{self, Mark},
    shm_image::ShmImage,
};

#[derive(Clone, PartialEq)]
pub struct PreviewSpec {
    pub key: &'static str,
    pub tools: ToolsConfig,
    pub font: FontConfig,
    /// 工作台布局和图像显示使用窗口 DPI，笔宽与字号使用原生编辑器倍率。
    pub ui_scale: f32,
    pub mark_scale: f32,
    pub theme: Theme,
}

impl PreviewSpec {
    pub fn label(&self) -> String {
        let (kind, n) = settings::preview(&self.tools, self.key);
        match kind {
            marks::BLUR_RECT if n > 20 => format!("{n} · 生效 20"),
            marks::BLUR_RECT => n.to_string(),
            marks::MOSAIC_RECT if n < 2 => format!("{n} px · 生效 2 px"),
            marks::HIGHLIGHTER => {
                let diameter = self.diameter(kind, n);
                format!("{n} px · 落笔 {diameter} 物理像素")
            }
            _ => format!("{n} px"),
        }
    }

    fn width(&self, n: u32) -> u32 {
        ((n as f32 * self.mark_scale).round() as u32).clamp(1, 4096)
    }

    fn diameter(&self, kind: u8, n: u32) -> u32 {
        let width = self.width(n);
        if kind == marks::HIGHLIGHTER {
            (width * 3).clamp(6, 4096)
        } else {
            width
        }
    }
}

/// 每个工作台只保留当前底图和一套字体缓存。拖动时避免重复创建共享内存或查询系统字体。
#[derive(Default)]
pub struct PreviewRenderer {
    source: Option<(ShmImage, Theme, bool)>,
    font: FontConfig,
    fonts: Fonts,
}

impl PreviewRenderer {
    pub fn render(&mut self, spec: &PreviewSpec, max_size: (u32, u32)) -> Result<Sample, String> {
        let s = spec.ui_scale;
        if !s.is_finite() || s <= 0. || max_size.0 == 0 || max_size.1 == 0 {
            return Err("没有可用的预览区域".into());
        }
        if self.font != spec.font {
            self.font = spec.font.clone();
            self.fonts = Fonts::from_config(self.font.clone());
        }
        let (kind, n) = settings::preview(&spec.tools, spec.key);
        let t = spec.theme;
        let stroke = spec.width(n);
        let d = spec.diameter(kind, n) as f32;
        let font_size = n as f32 * spec.mark_scale;
        let text = match kind {
            marks::TEXT => "Aa 文字",
            marks::NUMBER => "1",
            _ => "",
        };
        let (ink, extent) = if text.is_empty() {
            ([0.; 4], (0., 0.))
        } else {
            // 首次载入中文回退字体时会清空先前的字形缓存。先排完整行，
            // 再量墨迹，避免首帧只按中文部分居中而把英文裁掉。
            let (tw, th, _, _) = self.fonts.measure(text, font_size, f32::INFINITY);
            (ink_bounds(&mut self.fonts, text, font_size)?, (tw, th))
        };
        // 描边向内生长。随线宽扩大样张内孔，使局部预览依然能辨认方形和圆形的内轮廓。
        let (limit_w, limit_h) = Sample::bounded_size(max_size.0, max_size.1);
        let hole = (20. * s).max((d * 0.5).min(limit_w.min(limit_h) as f32 * 0.45));
        let side = (48. * s).max(2. * d + hole);
        // 箭头头部长度和序号圆底按原生标注的几何尺寸留位。
        let head = (4. * d).max(14.);
        let (object_w, object_h) = match kind {
            marks::RECTANGLE => (side + 44. * s, side),
            marks::SQUARE | marks::CIRCLE => (side, side),
            marks::ARROW => ((106. * s).max(head + 48. * s), head),
            marks::TEXT => (ink[2] - ink[0], ink[3] - ink[1]),
            marks::NUMBER => (1.4 * font_size, 1.4 * font_size),
            marks::MOSAIC_RECT => (3. * n as f32, 2. * n as f32),
            marks::BLUR_RECT => (0., 0.),
            _ => (d + 76. * s, d),
        };
        let fit = |base: f32, desired: f32, limit: u32| {
            ((base * s).max(desired + 16. * s).ceil() as u32).min(limit)
        };
        let (width, height) = Sample::bounded_size(
            fit(148., object_w, max_size.0),
            fit(68., object_h, max_size.1),
        );
        let (w, h) = (width as f32, height as f32);
        let brush = marks::is_brush(kind) || kind == marks::LINE;
        // 线段可缩短，线宽不可缩小。按窗口裁剪后仍按实际笔宽绘制可见部分。
        let crop_x = if brush { d > w } else { object_w > w };
        let crop_y = object_h > h;
        let x = ((w - object_w) * 0.5).round();
        let y = ((h - object_h) * 0.5).round();
        let mut layers = Vec::with_capacity(4);
        let color = match kind {
            marks::HIGHLIGHTER | marks::NUMBER => t.pink,
            _ => t.accent,
        };
        let mark = |x, y| Mark::new(kind, x, y, rgba(color), stroke);
        match kind {
            marks::RECTANGLE | marks::SQUARE | marks::CIRCLE => {
                let mut shape = mark(x, y);
                shape.update(x + object_w.round(), y + object_h.round());
                layers.push(shape);
            }
            marks::ARROW => {
                // 横向裁剪时保留箭尖。
                let x = x.min(w - object_w - 4. * s);
                let cy = ((h - d) * 0.5).floor() + d * 0.5;
                let mut arrow = mark(x, cy);
                arrow.update(x + object_w, cy);
                layers.push(arrow);
            }
            marks::TEXT => {
                let mut m = mark(x - ink[0], y - ink[1]);
                if crop_x {
                    // 截取首字形，避免大字号时只显示两个字之间的空隙。
                    let first = ink_bounds(&mut self.fonts, "A", font_size)?;
                    m.x1 = (w - first[2] - first[0]) * 0.5;
                    if crop_y {
                        m.y1 = h * 0.1 - first[1];
                    }
                }
                m.text = text.into();
                m.font_size = font_size;
                m.extent = extent;
                layers.push(m);
            }
            marks::NUMBER => {
                let mut m = mark(w * 0.5, (h * 0.5).max((ink[3] - ink[1]) * 0.5 + h * 0.1));
                m.font_size = font_size;
                layers.push(m);
            }
            marks::MOSAIC_RECT | marks::BLUR_RECT => {
                let mut effect = mark(0., 0.);
                effect.update(w, h);
                effect.strength = n;
                layers.push(effect);
            }
            _ => {
                let inset = (d * 0.5 + 8. * s).min((w - 1.) * 0.5);
                // 对齐笔迹两端的物理像素边界，奇数宽度的中心落在半像素上。
                let mut cy = ((h - d) * 0.5).floor().max(0.) + d * 0.5;
                // 橡皮擦只清除标注层，局部预览保留一截未擦除的彩条作为参照。
                if kind == marks::ERASER && crop_y {
                    cy += (h * 0.25).round();
                }
                self.brush_layers(spec, mark(inset, cy), (w, h), &mut layers);
            }
        }

        let effect = marks::is_effect(kind);
        self.prepare_source(width, height, t, effect)?;
        let source = &self.source.as_ref().unwrap().0;
        let region = RectPx::new(0, 0, width, height);
        let mut rgba = marks::composited(region, &layers, source, &mut self.fonts)?.take();
        if effect && brush {
            outline_brush(&mut rgba, width, &layers[0], t);
        }
        if crop_x || crop_y {
            torn_edges(&mut rgba, width, height, crop_x, crop_y, spec);
        }
        Ok(Sample {
            rgba,
            width,
            height,
            partial: crop_x || crop_y,
        })
    }

    fn prepare_source(
        &mut self,
        width: u32,
        height: u32,
        t: Theme,
        effect: bool,
    ) -> Result<(), String> {
        if self.source.as_ref().is_none_or(|(src, theme, scene)| {
            src.width() != width || src.height() != height || *theme != t || *scene != effect
        }) {
            let mut src = ShmImage::new(width, height, width * 4)?;
            if effect {
                landscape(&mut src, t);
            } else {
                let bg = bgra(t.surface);
                src.bytes_mut().as_chunks_mut::<4>().0.fill(bg);
            }
            self.source = Some((src, t, effect));
        }
        Ok(())
    }

    fn brush_layers(
        &mut self,
        spec: &PreviewSpec,
        mut line: Mark,
        (w, h): (f32, f32),
        layers: &mut Vec<Mark>,
    ) {
        let (t, s) = (spec.theme, spec.ui_scale);
        match line.kind {
            marks::ERASER => {
                for (i, color) in [t.accent, t.pink, t.green].into_iter().enumerate() {
                    let x = (i as f32 * w / 3.).round();
                    let mut band = Mark::new(marks::RECTANGLE, x + s, 0., rgba(color), w as u32);
                    band.update(((i + 1) as f32 * w / 3.).round() - s, h);
                    layers.push(band);
                }
            }
            marks::HIGHLIGHTER => {
                let mut word = Mark::new(marks::TEXT, 0., 0., rgba(t.highlighter_ink), 1);
                word.text = "Babry".into();
                word.font_size = 18. * s;
                let (tw, th, _, _) = self
                    .fonts
                    .measure(&word.text, word.font_size, f32::INFINITY);
                word.extent = (tw, th);
                word.x1 = (w - tw) * 0.5;
                word.y1 = (h - th) * 0.5;
                layers.push(word);
            }
            marks::PEN => {
                let d = line.width as f32;
                // 中部用一条连续水平线，避免细线接点落在半像素上时重复抗锯齿。
                let span = w - 2. * line.x1;
                let amplitude = ((span / 3. - d) * 0.24).min((h - d) * 0.15);
                if amplitude > 0. {
                    for i in (1..=14).chain(18..32) {
                        let u = i as f32 / 32.;
                        let phase = i.min(32 - i) as f32 / 14. * std::f32::consts::PI;
                        let dy = (u - 0.5).signum() * phase.sin().powi(2);
                        line.update(line.x1 + span * u, line.y1 + amplitude * dy);
                    }
                }
            }
            marks::MOSAIC => line.strength = spec.tools.mosaic_strength.default,
            marks::BLUR => line.strength = spec.tools.blur_strength.default,
            _ => {}
        }
        line.update(w - line.x1, line.y1);
        layers.push(line);
    }
}

/// 低强度下，平坦色块上的滤镜变化不明显。在笔刷外侧描出作用范围，避免覆盖实际效果。
fn outline_brush(pixels: &mut [u8], width: u32, brush: &Mark, t: Theme) {
    let r = brush.width as f32 * 0.5;
    let colors = [rgba(t.surface), rgba(t.ink)];
    for (y, row) in pixels.chunks_exact_mut(width as usize * 4).enumerate() {
        let dy = (y as f32 + 0.5 - brush.y1).abs();
        if dy > r + 2. {
            continue;
        }
        for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x = x as f32 + 0.5;
            let dx = x - x.clamp(brush.x1, brush.x2);
            let distance = dx * dx + dy * dy;
            if distance > r * r && distance <= (r + 2.).powi(2) {
                pixel.copy_from_slice(&colors[usize::from(distance > (r + 1.).powi(2))]);
            }
        }
    }
}

fn rgba(color: u32) -> [u8; 4] {
    [(color >> 16) as u8, (color >> 8) as u8, color as u8, 255]
}

fn bgra(color: u32) -> [u8; 4] {
    let [r, g, b, a] = rgba(color);
    [b, g, r, a]
}

fn ink_bounds(fonts: &mut Fonts, text: &str, size: f32) -> Result<[f32; 4], String> {
    let mut ink = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    fonts.text(text, 0., 0., size, f32::INFINITY, |path| {
        let b = path.bounds();
        ink = [
            ink[0].min(b.left()),
            ink[1].min(b.top()),
            ink[2].max(b.right()),
            ink[3].max(b.bottom()),
        ];
    });
    if ink[0] > ink[2] {
        return Err("预览字体缺少字形".into());
    }
    Ok(ink)
}

/// 只用主题色合成带有远山、落日和水面细节的底图。隐私工具无需读取桌面内容。
fn landscape(source: &mut ShmImage, t: Theme) {
    let (w, h) = (source.width() as f32, source.height() as f32);
    let [sky, sun, far, near, water, glint] =
        [t.tint, t.pink, t.accent, t.green, t.on_tint, t.green_tint].map(bgra);
    for (y, row) in source
        .bytes_mut()
        .chunks_exact_mut(w as usize * 4)
        .enumerate()
    {
        let v = y as f32 / h;
        for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let u = x as f32 / w;
            let c = if v > 0.71 {
                if y % 4 == 0 && (x + 3 * y) % 29 < 12 {
                    glint
                } else {
                    water
                }
            } else if v > 0.39 + (u - 0.77).abs() * 0.85 || v > 0.54 + (u - 0.03).abs() * 0.8 {
                near
            } else if v > 0.19 + (u - 0.25).abs() * 1.36 || v > 0.28 + (u - 0.91).abs() * 1.25 {
                far
            } else if ((u - 0.61) * w / h).powi(2) + (v - 0.33).powi(2) < 0.16 * 0.16 {
                sun
            } else {
                sky
            };
            pixel.copy_from_slice(&c);
        }
    }
}

/// 裁剪只发生在样张画布内，锯齿标出未显示的部分。
fn torn_edges(
    pixels: &mut [u8],
    w: u32,
    h: u32,
    horizontal: bool,
    vertical: bool,
    spec: &PreviewSpec,
) {
    let bg = rgba(spec.theme.surface);
    let tooth = (6. * spec.ui_scale).round().max(1.) as u32;
    let cut = |pos: u32| (pos % (2 * tooth)).abs_diff(tooth);
    let mut clear = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        pixels[i..i + 4].copy_from_slice(&bg);
    };
    if horizontal {
        for y in 0..h {
            for x in 0..cut(y).min(w / 2) {
                clear(x, y);
                clear(w - 1 - x, y);
            }
        }
    }
    if vertical {
        for x in 0..w {
            for y in 0..cut(x).min(h / 2) {
                clear(x, y);
                clear(x, h - 1 - y);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{NAMES, range};

    fn spec(key: &'static str) -> PreviewSpec {
        PreviewSpec {
            key,
            tools: ToolsConfig::default(),
            font: FontConfig::default(),
            ui_scale: 1.,
            mark_scale: 1.,
            theme: Theme::light(),
        }
    }

    #[test]
    fn every_control_renders_bounded_opaque_samples_in_both_palettes() {
        let mut renderer = PreviewRenderer::default();
        for &(key, _) in NAMES {
            let mut request = spec(key);
            for theme in [Theme::light(), Theme::dark()] {
                request.theme = theme;
                let a = renderer.render(&request, (320, 174)).unwrap();
                assert!(!a.partial, "{key}");
                assert_eq!(a.rgba.len(), (a.width * a.height * 4) as usize);
                assert!(a.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
                assert!(
                    a.rgba
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|p| *p != rgba(theme.surface)),
                    "{key}"
                );
                let mut large = request.clone();
                let strength = key.ends_with("_strength");
                range(&mut large.tools, key).default = if strength { 64 } else { 1024 };
                let b = renderer.render(&large, (256, 148)).unwrap();
                assert!(b.width <= 256 && b.height <= 148);
                assert_eq!(b.partial, !strength, "{key}");
                assert!(a.rgba != b.rgba, "{key}");
                if matches!(key, "rectangle" | "square" | "circle") {
                    let center = ((b.height / 2 * b.width + b.width / 2) * 4) as usize;
                    assert_eq!(b.rgba[center..center + 4], rgba(theme.surface));
                    assert!(b.rgba.as_chunks::<4>().0.contains(&rgba(theme.accent)));
                }
            }
        }
    }

    #[test]
    fn pen_and_line_match_editor_pixel_width_even_past_twelve() {
        let mut renderer = PreviewRenderer::default();
        for key in ["pen", "line"] {
            let mut request = spec(key);
            for (ui, mark) in [
                (1., 1.),
                (1.25, 1.25),
                (1.5, 1.5),
                (2., 2.),
                (1.25, 1.),
                (1.5, 1.),
                (2., 1.),
            ] {
                request.ui_scale = ui;
                request.mark_scale = mark;
                for n in 1..=64 {
                    range(&mut request.tools, key).default = n;
                    let a = renderer.render(&request, (480, 272)).unwrap();
                    let middle = a.width as usize / 2 * 4;
                    let ink = a
                        .rgba
                        .chunks_exact(a.width as usize * 4)
                        .filter(|row| row[middle..middle + 4] == rgba(request.theme.accent))
                        .count();
                    assert_eq!(
                        ink,
                        (n as f32 * mark).round() as usize,
                        "{key} {n} px, ui={ui}, mark={mark}"
                    );
                }
            }
        }
    }

    #[test]
    fn x11_dpi_changes_the_canvas_but_not_the_mark() {
        let mut renderer = PreviewRenderer::default();
        let mut request = spec("highlighter");
        request.tools.highlighter.default = 13;
        request.ui_scale = 2.;
        assert_eq!(request.label(), "13 px · 落笔 39 物理像素");

        for key in ["text", "number"] {
            request.key = key;
            let sample = |renderer: &mut PreviewRenderer, request: &PreviewSpec| {
                let a = renderer.render(request, (600, 320)).unwrap();
                let ink = a
                    .rgba
                    .chunks_exact(a.width as usize * 4)
                    .filter(|row| {
                        row.as_chunks::<4>()
                            .0
                            .iter()
                            .any(|p| *p != rgba(request.theme.surface))
                    })
                    .count();
                (a.height, ink)
            };
            request.ui_scale = 1.;
            let (h1, ink1) = sample(&mut renderer, &request);
            request.ui_scale = 2.;
            let (h2, ink2) = sample(&mut renderer, &request);
            assert_eq!(h2, 2 * h1);
            assert!(ink1 > 0);
            assert_eq!(ink1, ink2, "{key}");
        }
    }

    #[test]
    fn highlight_diameter_uses_rounded_physical_width_before_multiplying() {
        let mut request = spec("highlighter");
        request.ui_scale = 1.5;
        request.mark_scale = 1.5;
        request.tools.highlighter.default = 13;
        assert_eq!(request.label(), "13 px · 落笔 60 物理像素");
        request.tools.highlighter.default = 1;
        assert_eq!(request.diameter(marks::HIGHLIGHTER, 1), 6);
        assert_eq!(request.diameter(marks::HIGHLIGHTER, 1024), 4096);
    }

    #[test]
    fn highlight_and_eraser_change_the_correct_number_of_rows() {
        let mut renderer = PreviewRenderer::default();
        for (key, expected) in [("highlighter", 48), ("eraser", 16)] {
            let mut request = spec(key);
            request.ui_scale = 1.25;
            request.mark_scale = 1.25;
            range(&mut request.tools, key).default = 13;
            let a = renderer.render(&request, (248, 152)).unwrap();
            let column = a.width as usize / 4 * 4;
            let rows = a
                .rgba
                .chunks_exact(a.width as usize * 4)
                .filter(|row| {
                    (row[column..column + 4] == rgba(request.theme.surface)) == (key == "eraser")
                })
                .count();
            assert_eq!(rows, expected, "{key}");
        }
    }

    #[test]
    fn mixed_text_is_centered_on_first_render_and_after_changing_fonts() {
        let mut renderer = PreviewRenderer::default();
        let mut request = spec("text");
        request.tools.text.default = 41;
        for font in [
            FontConfig::default(),
            FontConfig {
                en: Some("DejaVu Sans".into()),
                zh: Some("Noto Sans CJK SC".into()),
            },
        ] {
            request.font = font;
            let first = renderer.render(&request, (460, 180)).unwrap();
            let next = renderer.render(&request, (460, 180)).unwrap();
            assert!(first.rgba == next.rgba);
            let columns = first
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    (*p != rgba(request.theme.surface)).then_some(i % first.width as usize)
                });
            let left = columns.clone().min().unwrap();
            let right = first.width as usize - 1 - columns.max().unwrap();
            assert!(
                left > 0 && right > 0 && left.abs_diff(right) <= 2,
                "left={left}, right={right}"
            );
        }
    }

    #[test]
    fn effects_use_draft_strength_and_expose_native_limits() {
        let mut renderer = PreviewRenderer::default();
        for (key, strength, a, b, expected) in [
            ("mosaic", "mosaic_strength", 2, 1, "1 px · 生效 2 px"),
            ("blur", "blur_strength", 20, 64, "64 · 生效 20"),
        ] {
            let mut request = spec(key);
            let baseline = renderer.render(&request, (256, 148)).unwrap();
            range(&mut request.tools, strength).default = a;
            let changed = renderer.render(&request, (256, 148)).unwrap();
            assert!(baseline.rgba != changed.rgba, "{key}");
            request.key = strength;
            let edge = renderer.render(&request, (256, 148)).unwrap();
            range(&mut request.tools, strength).default = b;
            assert_eq!(request.label(), expected);
            let clamped = renderer.render(&request, (256, 148)).unwrap();
            assert!(edge.rgba == clamped.rgba, "{key}");
        }
    }
}
