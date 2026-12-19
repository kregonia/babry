//! 选色器状态与输入处理；绘制与几何布局由当前 HUD 插件负责。
use super::*;

const fn rgb(hex: u32) -> ColorValue {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Hex,
    Opacity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    SaturationValue,
    Hue,
    Alpha,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Tab(bool),
    Sample,
    Swatch(usize),
    Recent(usize),
    Adjust(Track),
    Input(Field),
    Copy,
    Background,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Picker {
    pub custom: bool,
    pub sampling: bool,
    pub input: Option<(Field, String)>,
    pub recent: Vec<ColorValue>,
    // 保留色相和饱和度，拖至黑色再返回时不能从 RGB 反推。
    hsv: [f32; 3],
}

impl Default for Picker {
    fn default() -> Self {
        Self {
            custom: false,
            sampling: false,
            input: None,
            recent: Vec::new(),
            hsv: to_hsv(QUICK_COLORS[0], 0.),
        }
    }
}

fn to_hsv([r, g, b, _]: ColorValue, last: f32) -> [f32; 3] {
    let (r, g, b) = (r as f32, g as f32, b as f32);
    let v = r.max(g).max(b);
    let d = v - r.min(g).min(b);
    if d == 0. {
        return [last, 0., v / 255.];
    }
    let h = if v == r {
        (g - b) / d
    } else if v == g {
        2. + (b - r) / d
    } else {
        4. + (r - g) / d
    };
    [h.rem_euclid(6.) * 60., d / v, v / 255.]
}

#[cfg(test)]
fn from_hsv([h, s, v]: [f32; 3], a: u8) -> ColorValue {
    let f = |n: f32| {
        let k = (n + h / 60.) % 6.;
        (255. * v * (1. - s * k.min(4. - k).clamp(0., 1.))).round() as u8
    };
    [f(5.), f(3.), f(1.), a]
}

pub fn hex([r, g, b, _]: ColorValue) -> String {
    format!("{r:02X}{g:02X}{b:02X}")
}

#[cfg(test)]
fn opacity(a: u8) -> u32 {
    (u32::from(a) * 100 + 127) / 255
}

impl Picker {
    pub(crate) fn hsv(&self) -> [f32; 3] {
        self.hsv
    }

    pub(crate) fn set_hsv(&mut self, hsv: [f32; 3]) {
        self.hsv = hsv;
    }

    pub fn remember(&mut self, mut c: ColorValue) {
        c[3] = 255;
        self.recent.retain(|x| *x != c);
        self.recent.truncate(6);
        self.recent.insert(0, c);
    }

    pub fn type_char(&mut self, text: &str) {
        if let Some((field, buf)) = &mut self.input {
            for ch in text.chars() {
                match field {
                    Field::Hex if ch.is_ascii_hexdigit() && buf.len() < 6 => {
                        buf.push(ch.to_ascii_uppercase())
                    }
                    Field::Opacity if ch.is_ascii_digit() && buf.len() < 3 => buf.push(ch),
                    _ => {}
                }
            }
        }
    }
}

impl EditorUi {
    pub fn set_rgb(&mut self, mut c: ColorValue) {
        c[3] = self.color[3];
        self.picker.hsv = to_hsv(c, self.picker.hsv[0]);
        self.color = c;
    }

    pub fn finish_color_input(&mut self) -> Result<(), &'static str> {
        let Some((field, value)) = self.picker.input.take() else {
            return Ok(());
        };
        if value.is_empty() {
            return Ok(());
        }
        match field {
            Field::Hex => {
                let error = "请输入 3 位或 6 位十六进制色值";
                let n = u32::from_str_radix(&value, 16).map_err(|_| error)?;
                let n = match value.len() {
                    6 => n,
                    3 => (((n & 0xf00) << 8) | ((n & 0xf0) << 4) | (n & 15)) * 17,
                    _ => return Err(error),
                };
                self.set_rgb(rgb(n));
            }
            Field::Opacity => {
                let n = value
                    .parse::<u32>()
                    .ok()
                    .filter(|&n| n <= 100)
                    .ok_or("不透明度范围为 0 至 100%")?;
                self.color[3] = ((n * 255 + 50) / 100) as u8;
            }
        }
        Ok(())
    }

    pub fn adjust_color(&mut self, b: BoxF, track: Track, point: (f64, f64)) {
        let (hsv, color) = self.hud.adjust_color(self, b, track, point);
        self.picker.set_hsv(hsv);
        self.color = color;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swatches_and_black_round_trip_without_losing_hue() {
        for color in SWATCHES {
            assert_eq!(from_hsv(to_hsv(color, 0.), 255), color);
        }
        let mut ui = EditorUi::default();
        let b = BoxF::default();
        ui.adjust_color(b, Track::Hue, (18. + 304. / 3., 198.));
        ui.adjust_color(b, Track::SaturationValue, (400., 300.));
        assert_eq!(ui.color, rgb(0));
        ui.adjust_color(b, Track::SaturationValue, (400., 0.));
        assert_eq!(ui.color, rgb(0x00ff00));
        ui.adjust_color(b, Track::Alpha, (208., 292.));
        ui.set_rgb(rgb(0x22ffaa));
        assert_eq!(ui.color, [34, 255, 170, 128]);
    }

    #[test]
    fn hex_and_percent_reject_partial_or_out_of_range_input() {
        let mut ui = EditorUi::default();
        for (field, text, valid) in [
            (Field::Hex, "#0aF", true),
            (Field::Opacity, "50", true),
            (Field::Hex, "CC", false),
            (Field::Opacity, "101", false),
        ] {
            ui.picker.input = Some((field, String::new()));
            ui.picker.type_char(text);
            assert_eq!(ui.finish_color_input().is_ok(), valid);
        }
        assert_eq!(ui.color, [0, 170, 255, 128]);
        assert_eq!(hex(ui.color), "00AAFF");
        assert_eq!(opacity(ui.color[3]), 50);
    }

    #[test]
    fn recent_colors_are_unique_and_only_the_last_seven_are_kept() {
        let mut p = Picker::default();
        for c in SWATCHES {
            p.remember(c);
        }
        let mut last = SWATCHES[28];
        last[3] = 123;
        p.remember(last);
        assert_eq!(p.recent.len(), 7);
        assert_eq!(p.recent[0], SWATCHES[28]);
        assert_eq!(p.recent[1], SWATCHES[31]);
    }

    #[test]
    fn picker_and_toolbar_targets_fit_compact_and_wide_screens() {
        for screen in [
            (360, 640),
            (480, 600),
            (640, 480),
            (720, 600),
            (1024, 768),
            (1920, 1080),
        ] {
            for tool in [1, 8, 10] {
                let mut ui = EditorUi {
                    editing: true,
                    tool,
                    effect: 1,
                    ocr_enabled: true,
                    ..Default::default()
                };
                let sel = BoxF::default();
                let bar = ui.toolbar(screen, sel);
                assert!(
                    bar.x >= 0.
                        && bar.y >= 0.
                        && bar.x + bar.width <= screen.0 as f32
                        && bar.y + bar.height <= screen.1 as f32
                );
                ui.menu = Some(Menu::Colors);
                let b = ui.menu_box(screen, sel, Menu::Colors);
                assert!(
                    b.x >= 0.
                        && b.y >= 0.
                        && b.x + b.width <= screen.0 as f32
                        && b.y + b.height <= screen.1 as f32
                );
                assert_eq!(
                    ui.hit(
                        screen,
                        sel,
                        (f64::from(b.x + 146. + 64.), f64::from(b.y + 16. + 18.))
                    ),
                    Some(Action::Picker(Pick::Tab(true)))
                );
                assert_eq!(
                    ui.hit(
                        screen,
                        sel,
                        (f64::from(b.x + 286. + 18.), f64::from(b.y + 16. + 18.))
                    ),
                    Some(Action::Picker(Pick::Sample))
                );
            }
        }
    }
}
