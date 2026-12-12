use super::*;
impl BoxF {
    pub(in crate::native_ui) fn centered(self, size: f32) -> Self {
        rect(
            self,
            (self.width - size) / 2.,
            (self.height - size) / 2.,
            size,
            size,
        )
    }
}

impl Painter<'_> {
    fn ramp(&mut self, b: BoxF, r: f32, vertical: bool, colors: &[ColorValue]) {
        let end = if vertical {
            Point::from_xy(b.x, b.y + b.height)
        } else {
            Point::from_xy(b.x + b.width, b.y)
        };
        let stops = colors
            .iter()
            .enumerate()
            .map(|(i, &[r, g, b, a])| {
                GradientStop::new(
                    i as f32 / (colors.len() - 1) as f32,
                    Color::from_rgba8(r, g, b, a),
                )
            })
            .collect();
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(b.x, b.y),
            end,
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        ) && let Some(path) = rounded(b, r)
        {
            self.fill(
                &path,
                &Paint {
                    shader,
                    ..Paint::default()
                },
            );
        }
    }

    pub(in crate::native_ui) fn swatch(
        &mut self,
        b: BoxF,
        c: ColorValue,
        ui: &EditorUi,
        pal: &UiPalette,
    ) {
        let hover = b.contains(ui.pointer);
        let size = if b.height < 34. { 20. } else { 23. } + if hover { 1.5 } else { 0. };
        let dot = b.centered(size);
        let r = size / 2.;
        self.rect(dot, r, c);
        self.border(dot.inset(0.4), r - 0.4, pal.swatch_ring, 0.75);
        if ui.color[..3] == c[..3] {
            let light = u32::from(c[0]) * 299 + u32::from(c[1]) * 587 + u32::from(c[2]) * 114;
            let ring = if !(65000..210000).contains(&light) {
                pal.muted
            } else {
                c
            };
            self.border(dot.inset(-3.), r + 3., ring, 1.8);
            self.icon(
                "check",
                b.centered(16.),
                if light > 158000 { rgb(0x152138) } else { WHITE },
            );
        }
    }

    pub(in crate::native_ui) fn spectrum(&mut self, b: BoxF, ui: &EditorUi, pal: &UiPalette) {
        if ui.menu == Some(Menu::Colors) || b.contains(ui.pointer) {
            self.rect(b.inset(1.), 10., pal.hover_bg);
            self.border(b.inset(1.), 10., pal.hover_border, 1.);
        }
        // 一次生成高分辨率彩环，之后按当前输出比例采样。
        static WHEEL: OnceLock<Pixmap> = OnceLock::new();
        let wheel = WHEEL.get_or_init(|| {
            let mut image = Pixmap::new(96, 96).unwrap();
            for (i, pixel) in image.data_mut().chunks_exact_mut(4).enumerate() {
                let (x, y) = ((i % 96) as f32 - 47.5, (i / 96) as f32 - 47.5);
                let angle = x.atan2(-y).to_degrees().rem_euclid(360.);
                pixel.copy_from_slice(&from_hsv([angle, 0.8, 1.], 255));
            }
            image
        });
        let dot = b.centered(24.);
        let transform = Transform::from_scale(0.25, 0.25).post_translate(dot.x, dot.y);
        let shader = Pattern::new(
            wheel.as_ref(),
            SpreadMode::Pad,
            FilterQuality::Bilinear,
            1.,
            transform,
        );
        if let Some(path) = rounded(dot, 12.) {
            self.fill(
                &path,
                &Paint {
                    shader,
                    ..Paint::default()
                },
            )
        }
        self.rect(
            dot.inset(5.),
            7.,
            if ui.dark { rgb(0x242b35) } else { WHITE },
        );
        if !QUICK_COLORS.iter().any(|c| c[..3] == ui.color[..3]) {
            let [r, g, b, _] = ui.color;
            self.rect(dot.inset(7.), 5., [r, g, b, 255]);
        }
    }

    fn checker(&mut self, b: BoxF) {
        self.rect(b, 3., WHITE);
        for y in 0..(b.height / 5.).ceil() as u32 {
            for x in 0..(b.width / 5.).ceil() as u32 {
                if (x + y) % 2 == 0 {
                    let (x, y) = (x as f32 * 5., y as f32 * 5.);
                    self.rect(
                        rect(b, x, y, 5f32.min(b.width - x), 5f32.min(b.height - y)),
                        0.,
                        rgb(0xb2bac9),
                    );
                }
            }
        }
    }

    fn thumb(&mut self, b: BoxF, x: f32, y: f32, c: ColorValue) {
        let dot = rect(b, b.width * x - 7., b.height * y - 7., 14., 14.);
        self.rect(dot.inset(-2.), 9., [12, 25, 44, 95]);
        self.rect(dot, 7., c);
        self.border(dot, 7., WHITE, 2.);
    }

    fn centered_text(&mut self, fonts: &mut Fonts, b: BoxF, label: &str, c: ColorValue) {
        let (w, ..) = fonts.measure(label, 13., 200.);
        self.text(
            fonts,
            label,
            b.x + (b.width - w) / 2.,
            b.y + (b.height - 16.) / 2.,
            13.,
            c,
        );
    }
}

pub(in crate::native_ui) fn draw(
    p: &mut Painter<'_>,
    b: BoxF,
    ui: &EditorUi,
    pal: &UiPalette,
    fonts: &mut Fonts,
) {
    let state = &ui.picker;
    let get = |part| control(b, part);
    p.rect(rect(b, 18., 16., 256., 36.), 10., pal.divider);
    for custom in [false, true] {
        let r = get(Pick::Tab(custom));
        let active = state.custom == custom;
        if active {
            p.rect(r.inset(3.), 8., if ui.dark { rgb(0x424958) } else { WHITE });
            p.border(r.inset(3.), 8., pal.divider, 0.7);
        } else if r.contains(ui.pointer) {
            p.rect(r.inset(3.), 8., pal.hover_bg)
        }
        p.centered_text(
            fonts,
            r,
            if custom { "自定义" } else { "色板" },
            if active { pal.ink } else { pal.muted },
        );
    }
    let eye = get(Pick::Sample);
    if eye.contains(ui.pointer) {
        p.rect(eye, 10., pal.hover_bg)
    }
    p.border(eye, 10., pal.input_border, 1.);
    p.icon("pipette", eye.centered(21.), pal.ink);
    if state.custom {
        let [h, s, v] = state.hsv;
        let sv = get(Pick::Adjust(Track::SaturationValue));
        p.ramp(sv, 10., false, &[WHITE, from_hsv([h, 1., 1.], 255)]);
        p.ramp(sv, 10., true, &[[0; 4], rgb(0)]);
        p.thumb(sv, s, 1. - v, from_hsv(state.hsv, 255));
        let hue = get(Pick::Adjust(Track::Hue));
        let hues = [0., 60., 120., 180., 240., 300., 360.].map(|h| from_hsv([h, 1., 1.], 255));
        p.ramp(rect(hue, 0., 8., hue.width, 12.), 6., false, &hues);
        p.thumb(hue, h / 360., 0.5, WHITE);
    } else {
        for (i, &c) in SWATCHES.iter().enumerate() {
            p.swatch(get(Pick::Swatch(i)), c, ui, pal)
        }
    }
    p.text(fonts, "最近使用", b.x + 18., b.y + 226., 12., pal.muted);
    for i in 0..7 {
        let r = get(Pick::Recent(i));
        if let Some(&c) = state.recent.get(i) {
            p.swatch(r, c, ui, pal)
        } else {
            p.rect(r.centered(19.), 9.5, pal.divider)
        }
    }
    p.line(
        (b.x + 18., b.y + 261.),
        (b.x + 322., b.y + 261.),
        pal.divider,
        1.,
    );
    for field in [Field::Hex, Field::Opacity] {
        let mut r = get(Pick::Input(field));
        let input = state.input.as_ref().filter(|(f, _)| *f == field);
        if field == Field::Hex {
            r.width += get(Pick::Copy).width
        }
        p.rect(r, 10., pal.input_bg);
        p.border(
            r,
            10.,
            if input.is_some() {
                pal.input_focus_border
            } else {
                pal.input_border
            },
            1.,
        );
        let value = match field {
            Field::Hex => {
                let sample = rect(r, 7., 8., 20., 20.);
                if ui.color[3] < 255 {
                    p.checker(sample)
                }
                p.rect(sample, 4., ui.color);
                p.border(sample, 4., pal.divider, 0.8);
                let copy = get(Pick::Copy);
                if copy.contains(ui.pointer) {
                    p.rect(copy.inset(3.), 6., pal.hover_bg)
                }
                p.icon("copy", copy.centered(19.), pal.muted);
                format!(
                    "#{}",
                    input
                        .map(|(_, s)| s.clone())
                        .unwrap_or_else(|| hex(ui.color))
                )
            }
            Field::Opacity => format!(
                "{}%",
                input
                    .map(|(_, s)| s.clone())
                    .unwrap_or_else(|| opacity(ui.color[3]).to_string())
            ),
        };
        if field == Field::Hex {
            p.text(fonts, &value, r.x + 33., r.y + 10., 13., pal.input_text)
        } else {
            p.centered_text(fonts, r, &value, pal.input_text)
        }
    }
    let alpha = get(Pick::Adjust(Track::Alpha));
    let strip = rect(alpha, 0., 12., alpha.width, 10.);
    p.checker(strip);
    let [r, g, b, a] = ui.color;
    p.ramp(strip, 4., false, &[[r, g, b, 0], [r, g, b, 255]]);
    p.thumb(alpha, a as f32 / 255., 0.5, WHITE);
}
