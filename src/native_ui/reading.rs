//! 文字识别浮层。选择范围是原字符串的 UTF-8 字节位置，与显示折行无关。
use super::{Backdrop, BoxF, EditorUi, Fonts, UiPalette, painter};
use crate::ocr_text::Reading;
use std::{collections::HashMap, ops::Range, time::Instant};
use tiny_skia::Transform;

const SIZE: f32 = 16.;
const LINE: f32 = 26.;
const TOP: f32 = 54.;
const PAD: f32 = 18.;
const EXTRA: f32 = TOP + 52.;
type Point = (f64, f64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Body,
    Copy,
    Toggle,
    Close,
    Background,
}

pub struct Panel {
    pub bounds: BoxF,
    reading: Reading,
    raw: bool,
    widths: HashMap<char, f32>,
    // OCR 协议限制为 4 MiB。仅保存各行起始位置，无需逐字复制内容。
    starts: Vec<u32>,
    first: usize,
    visible: usize,
    anchor: usize,
    focus: usize,
    pub dragging: bool,
    pub pressed: Option<Hit>,
    revision: Instant,
}

impl Panel {
    pub(crate) fn new(
        reading: Reading,
        fonts: &mut Fonts,
        screen: (u32, u32),
        selection: BoxF,
        toolbar: BoxF,
    ) -> Self {
        let (w, h) = (screen.0 as f32, screen.1 as f32);
        let width = (w - 24.).clamp(1., 540.);
        let mut widths = HashMap::new();
        for ch in reading
            .text
            .chars()
            .chain(reading.original.iter().flat_map(|s| s.chars()))
        {
            widths.entry(ch).or_insert_with(|| {
                fonts
                    .measure(ch.encode_utf8(&mut [0; 4]), SIZE, f32::INFINITY)
                    .0
            });
        }
        let mut panel = Self {
            bounds: BoxF {
                width,
                ..BoxF::default()
            },
            reading,
            raw: false,
            widths,
            starts: vec![],
            first: 0,
            visible: 0,
            anchor: 0,
            focus: 0,
            dragging: false,
            pressed: None,
            revision: Instant::now(),
        };
        panel.layout();
        let max_rows = (((h - EXTRA - 24.) / LINE).floor() as usize).clamp(1, 12);
        panel.visible = panel.starts.len().clamp(3, 12).min(max_rows);
        let height = EXTRA + LINE * panel.visible as f32;
        let x =
            (selection.x + (selection.width - width) * 0.5).clamp(12., (w - width - 12.).max(12.));
        let below = (selection.y + selection.height).max(toolbar.y + toolbar.height) + 12.;
        let above = selection.y.min(toolbar.y) - height - 12.;
        let y = if below + height <= h - 12. {
            below
        } else if above >= 12. {
            above
        } else if toolbar.y > height + 24. {
            toolbar.y - height - 12.
        } else {
            (toolbar.y + toolbar.height + 12.)
                .min(h - height - 12.)
                .max(0.)
        };
        panel.bounds = BoxF {
            x: x.round(),
            y: y.round(),
            width,
            height,
        };
        panel
    }

    fn layout(&mut self) {
        let text = &self.reading.text;
        self.starts.clear();
        self.starts.push(0);
        let mut x = 0.;
        let mut word = None;
        let limit = self.bounds.width - 2. * PAD;
        for (i, c) in text.char_indices() {
            if c == '\n' {
                self.starts.push((i + 1) as u32);
                x = 0.;
                word = None;
                continue;
            }
            if c.is_ascii_alphanumeric() {
                word.get_or_insert((i, x));
            } else {
                word = None;
            }
            let width = self.widths[&c];
            if x > 0. && x + width > limit {
                // 英文优先在词前折行，单个超长词才在词内换行。
                let (start, consumed) = word
                    .take()
                    .filter(|&(_, offset)| offset > 0. && x - offset + width <= limit)
                    .unwrap_or((i, x));
                self.starts.push(start as u32);
                x -= consumed;
                if c.is_ascii_alphanumeric() {
                    word = Some((start, 0.));
                }
            }
            x += width;
        }
        self.anchor = 0;
        self.focus = 0;
        self.first = 0;
        self.revision = Instant::now();
    }

    fn row(&self, n: usize) -> Range<usize> {
        let start = self.starts[n] as usize;
        let end = self
            .starts
            .get(n + 1)
            .map_or(self.reading.text.len(), |i| *i as usize);
        let line = self.reading.text[start..end].trim_end_matches(['\n', '\r']);
        start..start + line.len()
    }

    fn caret(&self, p: Point) -> usize {
        let relative = ((p.1 as f32 - self.bounds.y - TOP) / LINE).floor().max(0.) as usize;
        let n = self.first + relative.min(self.visible - 1);
        if n >= self.starts.len() {
            return self.reading.text.len();
        }
        let row = self.row(n);
        let mut x = self.bounds.x + PAD;
        for (offset, c) in self.reading.text[row.clone()].char_indices() {
            let width = self.widths[&c];
            if (p.0 as f32) < x + width * 0.5 {
                return row.start + offset;
            }
            x += width;
        }
        row.end
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.focus)..self.anchor.max(self.focus)
    }

    pub fn copy_text(&self) -> &str {
        if self.anchor == self.focus {
            &self.reading.text
        } else {
            &self.reading.text[self.selection()]
        }
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.focus = self.reading.text.len();
        self.dragging = false;
    }

    pub fn toggle(&mut self) {
        if let Some(original) = &mut self.reading.original {
            std::mem::swap(original, &mut self.reading.text);
            self.raw = !self.raw;
            self.layout();
        }
    }

    pub fn page(&mut self, direction: i32) {
        self.scroll(direction * self.visible as i32);
    }

    pub fn scroll(&mut self, steps: i32) {
        self.first = self
            .first
            .saturating_add_signed(steps as isize)
            .min(self.starts.len().saturating_sub(self.visible));
    }

    pub fn begin(&mut self, p: Point, extend: bool) {
        self.dragging = true;
        self.focus = self.caret(p);
        if !extend {
            self.anchor = self.focus;
        }
    }

    pub fn drag(&mut self, p: Point) {
        let y = p.1 as f32 - self.bounds.y - TOP;
        if y < 0. {
            self.scroll(-1);
        } else if y >= self.visible as f32 * LINE {
            self.scroll(1);
        }
        self.focus = self.caret(p);
    }

    fn buttons(&self) -> [(Hit, BoxF); 3] {
        let b = self.bounds;
        let right = b.x + b.width;
        let bottom = b.y + b.height;
        [
            (
                Hit::Close,
                BoxF {
                    x: right - 42.,
                    y: b.y + 8.,
                    width: 32.,
                    height: 30.,
                },
            ),
            (
                Hit::Copy,
                BoxF {
                    x: right - 126.,
                    y: bottom - 42.,
                    width: 112.,
                    height: 32.,
                },
            ),
            (
                Hit::Toggle,
                BoxF {
                    x: right - 152.,
                    y: b.y + 8.,
                    width: 106.,
                    height: 30.,
                },
            ),
        ]
    }
    pub fn hit(&self, p: Point) -> Option<Hit> {
        let b = self.bounds;
        if !b.contains(p) {
            return None;
        }
        for (action, rect) in self.buttons() {
            if rect.contains(p) && (action != Hit::Toggle || self.reading.original.is_some()) {
                return Some(action);
            }
        }
        let y = p.1 as f32 - b.y;
        Some(if (TOP - 5. ..b.height - EXTRA + TOP + 5.).contains(&y) {
            Hit::Body
        } else {
            Hit::Background
        })
    }

    pub(super) fn key(&self, p: Point) -> super::Popup {
        super::Popup::Reading(
            self.revision,
            self.first,
            self.anchor,
            self.focus,
            self.hit(p),
        )
    }

    pub(super) fn draw(
        &self,
        bytes: &mut [u8],
        size: (u32, u32),
        transform: Transform,
        ui: &EditorUi,
        fonts: &mut Fonts,
        backdrop: Option<Backdrop<'_>>,
    ) -> Result<(), String> {
        let dark = ui.dark;
        let pointer = ui.pointer;
        let sharp = ui.hud.is_sharp();
        let rad = |r: f32| if sharp { 0. } else { r };
        ui.hud
            .draw_panel(bytes, size, transform, self.bounds, rad(15.), dark, backdrop)?;
        let mut p = painter(bytes, size, transform)?;
        let pal = UiPalette::for_mode(dark);
        let b = self.bounds;
        let right = b.x + b.width;
        let bottom = b.y + b.height;
        let left = b.x + PAD;
        let selected = self.selection();
        let theme_accent = ui.hud.selection_border(dark);
        let accent = if sharp {
            theme_accent
        } else if dark {
            [131, 226, 192, 255]
        } else {
            [24, 119, 93, 255]
        };
        let highlight = if sharp {
            [theme_accent[0], theme_accent[1], theme_accent[2], if dark { 76 } else { 52 }]
        } else if dark {
            [43, 100, 89, 255]
        } else {
            [183, 237, 215, 255]
        };
        let copy_bg = |hover: bool| {
            if sharp {
                if hover {
                    [
                        theme_accent[0].saturating_sub(18),
                        theme_accent[1].saturating_sub(18),
                        theme_accent[2].saturating_sub(18),
                        255,
                    ]
                } else {
                    theme_accent
                }
            } else if hover {
                pal.snapped_top
            } else {
                pal.snapped_bottom
            }
        };
        let copy_ink = if sharp { [255, 255, 255, 255] } else { pal.snapped_text };
        p.icon(
            "ocr",
            BoxF {
                x: left,
                y: b.y + 14.,
                width: 18.,
                height: 18.,
            },
            accent,
        );
        if b.width > 300. {
            p.text(fonts, "识别结果", left + 26., b.y + 13., 14., pal.ink);
        }
        for y in [b.y + 46., bottom - 52.] {
            p.line((left, y), (right - PAD, y), pal.divider, 1.);
        }
        let text = &self.reading.text;
        for i in 0..self.visible.min(self.starts.len() - self.first) {
            let y = b.y + TOP + i as f32 * LINE;
            let row = self.row(self.first + i);
            let start = selected.start.max(row.start);
            let end = selected.end.min(row.end);
            if start < end {
                let width = |s: &str| s.chars().map(|c| self.widths[&c]).sum::<f32>();
                p.rect(
                    BoxF {
                        x: left + width(&text[row.start..start]),
                        y,
                        width: width(&text[start..end]),
                        height: LINE,
                    },
                    rad(3.),
                    highlight,
                );
            }
            p.text(fonts, &text[row], left, y + 1., SIZE, pal.ink);
        }
        if self.starts.len() > self.visible {
            let track = LINE * self.visible as f32;
            let height = (track * self.visible as f32 / self.starts.len() as f32).max(16.);
            let y = b.y
                + TOP
                + (track - height) * self.first as f32 / (self.starts.len() - self.visible) as f32;
            p.rect(
                BoxF {
                    x: right - 9.,
                    y,
                    width: 4.,
                    height,
                },
                rad(2.),
                pal.slider_track,
            );
        }
        if b.width > 328. {
            p.text(
                fonts,
                if selected.is_empty() {
                    "拖选文字    Ctrl+A 全选"
                } else {
                    "Ctrl+C 复制选中内容"
                },
                left,
                bottom - 35.,
                12.,
                pal.muted,
            );
        }
        for (action, r) in self.buttons() {
            let hover = r.contains(pointer);
            match action {
                Hit::Copy => {
                    p.rect(r, rad(9.), copy_bg(hover));
                    p.icon(
                        "copy",
                        BoxF {
                            width: 16.,
                            x: r.x + 12.,
                            ..r.inset(8.)
                        },
                        copy_ink,
                    );
                    p.text(
                        fonts,
                        if selected.is_empty() {
                            "复制全部"
                        } else {
                            "复制选中"
                        },
                        r.x + 35.,
                        r.y + 6.5,
                        14.,
                        copy_ink,
                    );
                }
                Hit::Close => {
                    if hover {
                        p.rect(r, rad(8.), pal.hover_bg);
                    }
                    p.icon("cancle", r.inset(7.), pal.muted);
                }
                Hit::Toggle if self.reading.original.is_some() => {
                    if hover {
                        p.rect(r, rad(8.), pal.hover_bg);
                    }
                    p.text(fonts, "合并断行", r.x + 6., r.y + 6., 13., pal.muted);
                    let x = r.x + 68.;
                    p.rect(
                        BoxF {
                            x,
                            y: r.y + 7.,
                            width: 30.,
                            height: 16.,
                        },
                        rad(8.),
                        if self.raw { pal.slider_track } else { accent },
                    );
                    p.rect(
                        BoxF {
                            x: x + if self.raw { 2. } else { 16. },
                            y: r.y + 9.,
                            width: 12.,
                            height: 12.,
                        },
                        rad(6.),
                        if !sharp && dark && !self.raw {
                            pal.active_ink
                        } else {
                            [255; 4]
                        },
                    );
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn panel(text: String, original: Option<String>) -> Panel {
        Panel::new(
            Reading { text, original },
            &mut Fonts::new(),
            (900, 600),
            BoxF::default(),
            BoxF::default(),
        )
    }

    #[test]
    fn visual_wrap_never_adds_clipboard_breaks() {
        let text = "连续的中文 ABC repeated words ".repeat(30);
        let mut panel = panel(text.clone(), Some("原始\n文本".into()));
        assert!(panel.starts.len() > panel.visible);
        let x = panel.bounds.x + PAD;
        let y = panel.bounds.y + TOP + LINE / 2.;
        let end = panel.row(1).end;
        panel.begin(((x + 505.) as f64, (y + LINE) as f64), false);
        panel.drag((x as f64, y as f64));
        assert_eq!(panel.copy_text(), &text[..end]);
        panel.page(1);
        assert!(panel.first > 0);
        panel.select_all();
        assert_eq!(panel.copy_text(), text);
        panel.toggle();
        assert_eq!(panel.first, 0);
        assert_eq!(panel.copy_text(), "原始\n文本");
        panel.toggle();
        assert_eq!(panel.copy_text(), text);
    }

    #[test]
    fn scroll_and_extend_across_empty_lines() {
        let mut panel = panel("甲\n\n乙\n".repeat(10), None);
        let x = f64::from(panel.bounds.x + PAD);
        let y = f64::from(panel.bounds.y + TOP + LINE / 2.);
        panel.begin((x, y), false);
        panel.scroll(i32::MAX);
        assert_eq!(panel.first + panel.visible, panel.starts.len());
        panel.begin(
            (x + 100., y + f64::from(LINE) * (panel.visible - 2) as f64),
            true,
        );
        assert_eq!(panel.copy_text(), panel.reading.text.trim_end());
        panel.scroll(i32::MIN);
        assert_eq!(panel.first, 0);
    }
}
