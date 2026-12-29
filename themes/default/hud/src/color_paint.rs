//! 默认玻璃主题的选色器布局、命中测试、轨道调节与绘制。
use super::*;
use babry_hud_protocol::{
    HUD_ACTION_PICKER, HUD_FIELD_HEX, HUD_FIELD_OPACITY, HUD_MENU_COLORS, HUD_PICK_ADJUST,
    HUD_PICK_BACKGROUND, HUD_PICK_COPY, HUD_PICK_INPUT, HUD_PICK_RECENT, HUD_PICK_SAMPLE,
    HUD_PICK_SWATCH, HUD_PICK_TAB, HUD_TRACK_ALPHA, HUD_TRACK_HUE, HUD_TRACK_SV, HudActionC,
    HudFontApiC, HudHsv, HudRectF, HudRgba, HudStateC,
};
use std::sync::OnceLock;

pub(crate) const fn rgb(hex: u32) -> ColorValue {
    let [_, r, g, b] = hex.to_be_bytes();
    [r, g, b, 255]
}

pub const SWATCHES: [ColorValue; 32] = [
    rgb(0xffb9b4),
    rgb(0xffd2a3),
    rgb(0xffec96),
    rgb(0xa7ebc1),
    rgb(0x95e4ee),
    rgb(0xa3d5ff),
    rgb(0xc5baff),
    rgb(0xf6b0dc),
    rgb(0xff3b30),
    rgb(0xff9500),
    rgb(0xffd60a),
    rgb(0x34c759),
    rgb(0x00bfce),
    rgb(0x0a84ff),
    rgb(0x8055f2),
    rgb(0xf63c92),
    rgb(0xb51f35),
    rgb(0xc45c13),
    rgb(0x997200),
    rgb(0x13804b),
    rgb(0x087f8c),
    rgb(0x185abc),
    rgb(0x5932b4),
    rgb(0xb62072),
    rgb(0xffffff),
    rgb(0xe5e7eb),
    rgb(0xc5cad3),
    rgb(0x969ca8),
    rgb(0x636b77),
    rgb(0x424854),
    rgb(0x222732),
    rgb(0x000000),
];

pub(crate) fn from_hsv([h, s, v]: [f32; 3], a: u8) -> ColorValue {
    let f = |n: f32| {
        let k = (n + h / 60.) % 6.;
        (255. * v * (1. - s * k.min(4. - k).clamp(0., 1.))).round() as u8
    };
    [f(5.), f(3.), f(1.), a]
}

fn hex([r, g, b, _]: ColorValue) -> String {
    format!("{r:02X}{g:02X}{b:02X}")
}

fn opacity(a: u8) -> u32 {
    (u32::from(a) * 100 + 127) / 255
}

pub(crate) fn rect(b: HudRectF, x: f32, y: f32, width: f32, height: f32) -> HudRectF {
    HudRectF {
        x: b.x + x,
        y: b.y + y,
        width,
        height,
    }
}

pub(crate) fn centered(b: HudRectF, size: f32) -> HudRectF {
    rect(
        b,
        (b.width - size) / 2.,
        (b.height - size) / 2.,
        size,
        size,
    )
}

pub(crate) fn bounds(bar: HudRectF, anchor: HudRectF, screen: (u32, u32), grid: f32) -> HudRectF {
    let (width, height) = (340., 328.);
    let (w, h) = (screen.0 as f32, screen.1 as f32);
    let above = bar.y - 16. - height;
    let below = bar.y + bar.height + 16.;
    let mut x = anchor.x + anchor.width / 2. - width / 2.;
    let y = if above >= 8. || (below + height > h - 8. && bar.y > h - bar.y - bar.height) {
        above
    } else {
        below
    };
    if y < 8. || y + height > h - 8. {
        if anchor.x >= width + 20. {
            x = anchor.x - width - 12.;
        } else if anchor.x + anchor.width + width + 20. <= w {
            x = anchor.x + anchor.width + 12.;
        }
    }
    HudRectF {
        x: snap(x.clamp(8., (w - width - 8.).max(8.)), grid),
        y: snap(y.clamp(8., (h - height - 8.).max(8.)), grid),
        width,
        height,
    }
}

fn control(b: HudRectF, subkind: u8, arg: u32) -> HudRectF {
    match (subkind, arg) {
        (HUD_PICK_TAB, custom) => rect(b, if custom != 0 { 146. } else { 18. }, 16., 128., 36.),
        (HUD_PICK_SAMPLE, _) => rect(b, 286., 16., 36., 36.),
        (HUD_PICK_SWATCH, i) => rect(
            b,
            14. + 39. * (i % 8) as f32,
            63. + 37. * (i / 8) as f32,
            39.,
            36.,
        ),
        (HUD_PICK_RECENT, i) => rect(b, 78. + 35. * i as f32, 218., 35., 32.),
        (HUD_PICK_ADJUST, HUD_TRACK_SV_U32) => rect(b, 18., 65., 304., 114.),
        (HUD_PICK_ADJUST, HUD_TRACK_HUE_U32) => rect(b, 18., 184., 304., 28.),
        (HUD_PICK_INPUT, HUD_FIELD_HEX_U32) => rect(b, 18., 275., 103., 36.),
        (HUD_PICK_COPY, _) => rect(b, 121., 275., 32., 36.),
        (HUD_PICK_ADJUST, HUD_TRACK_ALPHA_U32) => rect(b, 166., 276., 84., 34.),
        (HUD_PICK_INPUT, HUD_FIELD_OPACITY_U32) => rect(b, 264., 275., 58., 36.),
        _ => b,
    }
}

const HUD_TRACK_SV_U32: u32 = HUD_TRACK_SV as u32;
const HUD_TRACK_HUE_U32: u32 = HUD_TRACK_HUE as u32;
const HUD_TRACK_ALPHA_U32: u32 = HUD_TRACK_ALPHA as u32;
const HUD_FIELD_HEX_U32: u32 = HUD_FIELD_HEX as u32;
const HUD_FIELD_OPACITY_U32: u32 = HUD_FIELD_OPACITY as u32;

fn pick_action(subkind: u8, u32_arg: u32) -> HudActionC {
    HudActionC {
        kind: HUD_ACTION_PICKER,
        subkind,
        _pad: [0; 2],
        u32_arg,
        color_arg: HudRgba::default(),
    }
}

pub(crate) fn hit(state: &HudStateC, b: HudRectF, pos: (f64, f64)) -> HudActionC {
    let fixed = [
        (HUD_PICK_TAB, 0),
        (HUD_PICK_TAB, 1),
        (HUD_PICK_SAMPLE, 0),
        (HUD_PICK_COPY, 0),
        (HUD_PICK_INPUT, HUD_FIELD_HEX_U32),
        (HUD_PICK_INPUT, HUD_FIELD_OPACITY_U32),
        (HUD_PICK_ADJUST, HUD_TRACK_ALPHA_U32),
    ];
    let mut parts = fixed
        .into_iter()
        .chain((0..state.picker_recent_len as u32).map(|i| (HUD_PICK_RECENT, i)))
        .chain(
            [HUD_TRACK_SV_U32, HUD_TRACK_HUE_U32]
                .into_iter()
                .filter(|_| state.picker_custom)
                .map(|t| (HUD_PICK_ADJUST, t)),
        )
        .chain(
            (0..if state.picker_custom {
                0
            } else {
                SWATCHES.len() as u32
            })
                .map(|i| (HUD_PICK_SWATCH, i)),
        );
    let (subkind, arg) = parts
        .find(|&(sub, arg)| control(b, sub, arg).contains(pos))
        .unwrap_or((HUD_PICK_BACKGROUND, 0));
    pick_action(subkind, arg)
}

pub(crate) fn adjust_color(
    state: &HudStateC,
    b: HudRectF,
    track: u8,
    point: (f64, f64),
) -> (HudHsv, HudRgba) {
    let r = control(b, HUD_PICK_ADJUST, u32::from(track));
    let x = ((point.0 as f32 - r.x) / r.width.max(1.0)).clamp(0., 1.);
    let mut hsv = state.picker_hsv.to_array();
    let mut color = state.color.to_array();
    match track {
        HUD_TRACK_SV => {
            hsv[1] = x;
            hsv[2] = 1. - ((point.1 as f32 - r.y) / r.height.max(1.0)).clamp(0., 1.);
            color = from_hsv(hsv, color[3]);
        }
        HUD_TRACK_HUE => {
            hsv[0] = 360. * x;
            color = from_hsv(hsv, color[3]);
        }
        HUD_TRACK_ALPHA => {
            color[3] = (255. * x).round() as u8;
        }
        _ => {}
    }
    (HudHsv::from_array(hsv), HudRgba::from_array(color))
}

impl Painter<'_> {
    fn ramp(&mut self, b: HudRectF, r: f32, vertical: bool, colors: &[ColorValue]) {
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

    pub(crate) fn swatch(
        &mut self,
        b: HudRectF,
        c: ColorValue,
        state: &HudStateC,
        pal: &UiPalette,
    ) {
        let pointer = (state.pointer.x, state.pointer.y);
        let current = state.color.to_array();
        let hover = b.contains(pointer);
        let size = if b.height < 34. { 20. } else { 23. } + if hover { 1.5 } else { 0. };
        let dot = centered(b, size);
        let r = size / 2.;
        self.rect(dot, r, c);
        self.border(dot.inset(0.4), r - 0.4, pal.swatch_ring, 0.75);
        if current[..3] == c[..3] {
            let light = u32::from(c[0]) * 299 + u32::from(c[1]) * 587 + u32::from(c[2]) * 114;
            let ring = if !(65000..210000).contains(&light) {
                pal.muted
            } else {
                c
            };
            self.border(dot.inset(-3.), r + 3., ring, 1.8);
            self.icon(
                "check",
                centered(b, 16.),
                if light > 158000 { rgb(0x152138) } else { WHITE },
            );
        }
    }

    pub(crate) fn spectrum(&mut self, b: HudRectF, state: &HudStateC, pal: &UiPalette) {
        let pointer = (state.pointer.x, state.pointer.y);
        let current = state.color.to_array();
        if state.menu == HUD_MENU_COLORS || b.contains(pointer) {
            self.rect(b.inset(1.), 10., pal.hover_bg);
            self.border(b.inset(1.), 10., pal.hover_border, 1.);
        }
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
        let dot = centered(b, 24.);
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
            );
        }
        self.rect(dot.inset(5.), 7., pal.picker_center);
        if !QUICK_COLORS.iter().any(|c| c[..3] == current[..3]) {
            let [r, g, b, _] = current;
            self.rect(dot.inset(7.), 5., [r, g, b, 255]);
        }
    }

    fn checker(&mut self, b: HudRectF) {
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

    fn thumb(&mut self, b: HudRectF, x: f32, y: f32, c: ColorValue) {
        let dot = rect(b, b.width * x - 7., b.height * y - 7., 14., 14.);
        self.rect(dot.inset(-2.), 9., [12, 25, 44, 95]);
        self.rect(dot, 7., c);
        self.border(dot, 7., WHITE, 2.);
    }

    fn centered_text(
        &mut self,
        fonts: Option<&HudFontApiC>,
        b: HudRectF,
        label: &str,
        c: ColorValue,
    ) {
        let w = font_measure(fonts, label, 13., 200.);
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

pub(crate) fn draw(
    p: &mut Painter<'_>,
    b: HudRectF,
    state: &HudStateC,
    pal: &UiPalette,
    fonts: Option<&HudFontApiC>,
) {
    let pointer = (state.pointer.x, state.pointer.y);
    let current = state.color.to_array();
    let get = |subkind, arg| control(b, subkind, arg);
    p.rect(rect(b, 18., 16., 256., 36.), 10., pal.picker_track);
    for custom in [false, true] {
        let r = get(HUD_PICK_TAB, u32::from(custom));
        let active = state.picker_custom == custom;
        if active {
            p.rect(r.inset(3.), 8., pal.picker_active);
            p.border(r.inset(3.), 8., pal.picker_edge, 0.7);
        } else if r.contains(pointer) {
            p.rect(r.inset(3.), 8., pal.hover_bg);
        }
        p.centered_text(
            fonts,
            r,
            if custom { "自定义" } else { "色板" },
            if active {
                pal.picker_ink
            } else if r.contains(pointer) {
                pal.hover_muted
            } else {
                pal.muted
            },
        );
    }
    let eye = get(HUD_PICK_SAMPLE, 0);
    if eye.contains(pointer) {
        p.rect(eye, 10., pal.hover_bg);
    }
    p.border(eye, 10., pal.input_border, 1.);
    p.icon("pipette", centered(eye, 21.), pal.ink);
    if state.picker_custom {
        let hsv = state.picker_hsv.to_array();
        let [h, s, v] = hsv;
        let sv = get(HUD_PICK_ADJUST, HUD_TRACK_SV_U32);
        p.ramp(sv, 10., false, &[WHITE, from_hsv([h, 1., 1.], 255)]);
        p.ramp(sv, 10., true, &[[0; 4], rgb(0)]);
        p.thumb(sv, s, 1. - v, from_hsv(hsv, 255));
        let hue = get(HUD_PICK_ADJUST, HUD_TRACK_HUE_U32);
        let hues = [0., 60., 120., 180., 240., 300., 360.].map(|h| from_hsv([h, 1., 1.], 255));
        p.ramp(rect(hue, 0., 8., hue.width, 12.), 6., false, &hues);
        p.thumb(hue, h / 360., 0.5, WHITE);
    } else {
        for (i, &c) in SWATCHES.iter().enumerate() {
            p.swatch(get(HUD_PICK_SWATCH, i as u32), c, state, pal);
        }
    }
    p.text(fonts, "最近使用", b.x + 18., b.y + 226., 12., pal.muted);
    let recent = if state.picker_recent_len == 0 || state.picker_recent_ptr.is_null() {
        &[][..]
    } else {
        // SAFETY: 宿主在调用期间保持 `picker_recent_ptr..+picker_recent_len` 有效。
        unsafe { core::slice::from_raw_parts(state.picker_recent_ptr, state.picker_recent_len) }
    };
    for i in 0..7 {
        let r = get(HUD_PICK_RECENT, i as u32);
        if let Some(&c) = recent.get(i) {
            p.swatch(r, c.to_array(), state, pal);
        } else {
            p.rect(centered(r, 19.), 9.5, pal.divider);
        }
    }
    p.line(
        (b.x + 18., b.y + 261.),
        (b.x + 322., b.y + 261.),
        pal.divider,
        1.,
    );
    let input_text = unsafe { state.picker_input_text.as_str() };
    for field in [HUD_FIELD_HEX, HUD_FIELD_OPACITY] {
        let mut r = get(HUD_PICK_INPUT, u32::from(field));
        let active_input = (state.picker_input_field == field).then_some(input_text);
        if field == HUD_FIELD_HEX {
            r.width += get(HUD_PICK_COPY, 0).width;
        }
        p.rect(r, 10., pal.input_bg);
        p.border(
            r,
            10.,
            if active_input.is_some() {
                pal.input_focus_border
            } else {
                pal.input_border
            },
            1.,
        );
        let value = if field == HUD_FIELD_HEX {
            let sample = rect(r, 7., 8., 20., 20.);
            if current[3] < 255 {
                p.checker(sample);
            }
            p.rect(sample, 4., current);
            p.border(sample, 4., pal.divider, 0.8);
            let copy = get(HUD_PICK_COPY, 0);
            if copy.contains(pointer) {
                p.rect(copy.inset(3.), 6., pal.hover_bg);
            }
            p.icon(
                "copy",
                centered(copy, 19.),
                if copy.contains(pointer) {
                    pal.hover_muted
                } else {
                    pal.muted
                },
            );
            format!(
                "#{}",
                active_input
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| hex(current))
            )
        } else {
            format!(
                "{}%",
                active_input
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| opacity(current[3]).to_string())
            )
        };
        if field == HUD_FIELD_HEX {
            p.text(fonts, &value, r.x + 33., r.y + 10., 13., pal.input_text);
        } else {
            p.centered_text(fonts, r, &value, pal.input_text);
        }
    }
    let alpha = get(HUD_PICK_ADJUST, HUD_TRACK_ALPHA_U32);
    let strip = rect(alpha, 0., 12., alpha.width, 10.);
    p.checker(strip);
    let [r, g, b, a] = current;
    p.ramp(strip, 4., false, &[[r, g, b, 0], [r, g, b, 255]]);
    p.thumb(alpha, a as f32 / 255., 0.5, WHITE);
}
