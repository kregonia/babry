//! 文字识别与翻译双联浮层。选择范围是原字符串的 UTF-8 字节位置，与显示折行无关。
//!
//! - 未启用翻译后端时，保持单个「识别结果」浮层，不显示任何翻译按钮。
//! - 启用翻译后端后：
//!   - 开启自动翻译：右侧弹出翻译框，中间带方向箭头，异步加载动画不阻塞左侧原文操作。
//!   - 关闭自动翻译：左侧顶栏显示「翻译」触发按钮，点击后带动画展开右侧翻译框。
use super::{Backdrop, BoxF, EditorUi, Fonts, UiPalette, painter};
use crate::{
    config::{TranslateConfig, language_label, language_short},
    ocr_text::Reading,
};
use std::{
    collections::HashMap,
    ops::Range,
    time::{Duration, Instant},
};
use tiny_skia::Transform;

const SIZE: f32 = 16.;
const LINE: f32 = 26.;
const TOP: f32 = 54.;
const PAD: f32 = 18.;
const EXTRA: f32 = TOP + 52.;
const GAP_H: f32 = 44.;
const GAP_V: f32 = 34.;
const EXPAND_MS: f32 = 200.;
const MENU_MS: f32 = 140.;
const FADE_MS: f32 = 180.;
type Point = (f64, f64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Body,
    Copy,
    Toggle,
    Close,
    TranslateTrigger,
    TransBody,
    TransCopy,
    TransRetry,
    TransClose,
    SourceLang,
    TargetLang,
    LangOption(usize),
    Background,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LangMenuKind {
    Source,
    Target,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransStatus {
    Idle,
    Loading(Instant),
    Ready {
        detected: Option<String>,
        since: Instant,
    },
    Error(String),
}

struct AnimProgress {
    from: f32,
    to: f32,
    start: Instant,
    duration_ms: f32,
}

impl AnimProgress {
    fn settled(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: Instant::now() - Duration::from_secs(1),
            duration_ms: EXPAND_MS,
        }
    }

    fn retarget(&mut self, target: f32, duration_ms: f32) {
        let now = self.value();
        if (self.to - target).abs() < 0.001 && (now - target).abs() < 0.001 {
            return;
        }
        self.from = now;
        self.to = target;
        self.start = Instant::now();
        self.duration_ms = duration_ms.max(1.);
    }

    fn value(&self) -> f32 {
        let t = (self.start.elapsed().as_secs_f32() * 1000. / self.duration_ms).clamp(0., 1.);
        let eased = ease_out_cubic(t);
        self.from + (self.to - self.from) * eased
    }

    fn active(&self) -> bool {
        self.start.elapsed().as_secs_f32() * 1000. < self.duration_ms
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1. - t.clamp(0., 1.);
    1. - u * u * u
}

fn scale_alpha(mut c: [u8; 4], factor: f32) -> [u8; 4] {
    c[3] = ((c[3] as f32) * factor.clamp(0., 1.)).round() as u8;
    c
}

struct TextPane {
    text: String,
    widths: HashMap<char, f32>,
    starts: Vec<u32>,
    first: usize,
    visible: usize,
    anchor: usize,
    focus: usize,
    dragging: bool,
}

impl TextPane {
    fn new(text: String, widths: HashMap<char, f32>) -> Self {
        Self {
            text,
            widths,
            starts: vec![0],
            first: 0,
            visible: 3,
            anchor: 0,
            focus: 0,
            dragging: false,
        }
    }

    fn set_text(&mut self, text: String, fonts: &mut Fonts, width: f32) {
        for ch in text.chars() {
            self.widths.entry(ch).or_insert_with(|| {
                fonts
                    .measure(ch.encode_utf8(&mut [0; 4]), SIZE, f32::INFINITY)
                    .0
            });
        }
        self.text = text;
        self.layout(width);
    }

    fn layout(&mut self, box_width: f32) {
        self.starts.clear();
        self.starts.push(0);
        let mut x = 0.;
        let mut word = None;
        let limit = (box_width - 2. * PAD).max(SIZE);
        for (i, c) in self.text.char_indices() {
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
            let width = self.widths.get(&c).copied().unwrap_or(SIZE);
            if x > 0. && x + width > limit {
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
    }

    fn row(&self, n: usize) -> Range<usize> {
        let start = self.starts[n] as usize;
        let end = self
            .starts
            .get(n + 1)
            .map_or(self.text.len(), |i| *i as usize);
        let line = self.text[start..end].trim_end_matches(['\n', '\r']);
        start..start + line.len()
    }

    fn caret(&self, b: BoxF, p: Point) -> usize {
        let relative = ((p.1 as f32 - b.y - TOP) / LINE).floor().max(0.) as usize;
        let n = self.first + relative.min(self.visible.saturating_sub(1));
        if n >= self.starts.len() {
            return self.text.len();
        }
        let row = self.row(n);
        let mut x = b.x + PAD;
        for (offset, c) in self.text[row.clone()].char_indices() {
            let width = self.widths.get(&c).copied().unwrap_or(SIZE);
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

    fn copy_text(&self) -> &str {
        if self.anchor == self.focus {
            &self.text
        } else {
            &self.text[self.selection()]
        }
    }

    fn select_all(&mut self) {
        self.anchor = 0;
        self.focus = self.text.len();
        self.dragging = false;
    }

    fn scroll(&mut self, steps: i32) {
        self.first = self
            .first
            .saturating_add_signed(steps as isize)
            .min(self.starts.len().saturating_sub(self.visible));
    }

    fn begin(&mut self, b: BoxF, p: Point, extend: bool) {
        self.dragging = true;
        self.focus = self.caret(b, p);
        if !extend {
            self.anchor = self.focus;
        }
    }

    fn drag(&mut self, b: BoxF, p: Point) {
        let y = p.1 as f32 - b.y - TOP;
        if y < 0. {
            self.scroll(-1);
        } else if y >= self.visible as f32 * LINE {
            self.scroll(1);
        }
        self.focus = self.caret(b, p);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_rows(
        &self,
        p: &mut super::Painter<'_>,
        fonts: &mut Fonts,
        b: BoxF,
        alpha: f32,
        ink: [u8; 4],
        highlight: [u8; 4],
        track_color: [u8; 4],
        rad: impl Fn(f32) -> f32,
    ) {
        let left = b.x + PAD;
        let right = b.x + b.width;
        let selected = self.selection();
        for i in 0..self.visible.min(self.starts.len().saturating_sub(self.first)) {
            let y = b.y + TOP + i as f32 * LINE;
            let row = self.row(self.first + i);
            let start = selected.start.max(row.start);
            let end = selected.end.min(row.end);
            if start < end {
                let width = |s: &str| {
                    s.chars()
                        .map(|c| self.widths.get(&c).copied().unwrap_or(SIZE))
                        .sum::<f32>()
                };
                p.rect(
                    BoxF {
                        x: left + width(&self.text[row.start..start]),
                        y,
                        width: width(&self.text[start..end]),
                        height: LINE,
                    },
                    rad(3.),
                    scale_alpha(highlight, alpha),
                );
            }
            p.text(
                fonts,
                &self.text[row],
                left,
                y + 1.,
                SIZE,
                scale_alpha(ink, alpha),
            );
        }
        if self.starts.len() > self.visible {
            let track = LINE * self.visible as f32;
            let height = (track * self.visible as f32 / self.starts.len() as f32).max(16.);
            let y = b.y
                + TOP
                + (track - height) * self.first as f32
                    / (self.starts.len() - self.visible).max(1) as f32;
            p.rect(
                BoxF {
                    x: right - 9.,
                    y,
                    width: 4.,
                    height,
                },
                rad(2.),
                scale_alpha(track_color, alpha),
            );
        }
    }
}

struct TranslateView {
    enabled: bool,
    expanded: bool,
    expand_anim: AnimProgress,
    status: TransStatus,
    source_lang: String,
    target_lang: String,
    languages: Vec<String>,
    lang_menu: Option<(LangMenuKind, Instant)>,
    pane: TextPane,
    active_right: bool,
    right_box: BoxF,
    arrow_box: BoxF,
    horizontal: bool,
}

pub struct Panel {
    pub bounds: BoxF,
    left_box: BoxF,
    screen: (u32, u32),
    selection: BoxF,
    toolbar: BoxF,
    reading: Reading,
    raw: bool,
    left_pane: TextPane,
    translate: TranslateView,
    pub dragging: bool,
    pub pressed: Option<Hit>,
    revision: Instant,
}

impl Panel {
    #[cfg(test)]
    pub(crate) fn new(
        reading: Reading,
        fonts: &mut Fonts,
        screen: (u32, u32),
        selection: BoxF,
        toolbar: BoxF,
    ) -> Self {
        Self::new_with_translate(reading, None, fonts, screen, selection, toolbar)
    }

    pub(crate) fn new_with_translate(
        reading: Reading,
        translate_cfg: Option<&TranslateConfig>,
        fonts: &mut Fonts,
        screen: (u32, u32),
        selection: BoxF,
        toolbar: BoxF,
    ) -> Self {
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
        let enabled = translate_cfg.is_some_and(TranslateConfig::is_available);
        let auto_expand = enabled && translate_cfg.is_some_and(|c| c.auto_translate);
        let (source_lang, target_lang, languages) = match translate_cfg {
            Some(cfg) => (
                cfg.source_lang.clone(),
                cfg.target_lang.clone(),
                cfg.effective_languages(),
            ),
            None => ("auto".into(), "zh-CN".into(), Vec::new()),
        };
        let left_text = reading.text.clone();
        let mut panel = Self {
            bounds: BoxF::default(),
            left_box: BoxF::default(),
            screen,
            selection,
            toolbar,
            reading,
            raw: false,
            left_pane: TextPane::new(left_text, widths),
            translate: TranslateView {
                enabled,
                expanded: auto_expand,
                expand_anim: if auto_expand {
                    AnimProgress {
                        from: 0.,
                        to: 1.,
                        start: Instant::now(),
                        duration_ms: EXPAND_MS,
                    }
                } else {
                    AnimProgress::settled(0.)
                },
                status: TransStatus::Idle,
                source_lang,
                target_lang,
                languages,
                lang_menu: None,
                pane: TextPane::new(String::new(), HashMap::new()),
                active_right: false,
                right_box: BoxF::default(),
                arrow_box: BoxF::default(),
                horizontal: true,
            },
            dragging: false,
            pressed: None,
            revision: Instant::now(),
        };
        panel.relayout();
        panel
    }

    fn relayout(&mut self) {
        let (w, h) = (self.screen.0 as f32, self.screen.1 as f32);
        let horizontal = w >= 880.;
        self.translate.horizontal = horizontal;
        let show_dual = self.translate.enabled && self.translate.expanded;

        if !show_dual {
            let width = (w - 24.).clamp(1., 540.);
            self.left_pane.layout(width);
            let max_rows = (((h - EXTRA - 24.) / LINE).floor() as usize).clamp(1, 12);
            self.left_pane.visible = self.left_pane.starts.len().clamp(3, 12).min(max_rows);
            let height = EXTRA + LINE * self.left_pane.visible as f32;
            let x = (self.selection.x + (self.selection.width - width) * 0.5)
                .clamp(12., (w - width - 12.).max(12.));
            let below = (self.selection.y + self.selection.height)
                .max(self.toolbar.y + self.toolbar.height)
                + 12.;
            let above = self.selection.y.min(self.toolbar.y) - height - 12.;
            let y = if below + height <= h - 12. {
                below
            } else if above >= 12. {
                above
            } else if self.toolbar.y > height + 24. {
                self.toolbar.y - height - 12.
            } else {
                (self.toolbar.y + self.toolbar.height + 12.)
                    .min(h - height - 12.)
                    .max(0.)
            };
            self.left_box = BoxF {
                x: x.round(),
                y: y.round(),
                width,
                height,
            };
            self.translate.right_box = BoxF {
                x: (x + width + GAP_H).round(),
                y: y.round(),
                width,
                height,
            };
            self.translate.arrow_box = BoxF {
                x: (x + width).round(),
                y: (y + (height - 34.) * 0.5).round(),
                width: GAP_H,
                height: 34.,
            };
        } else if horizontal {
            let width = ((w - 24. - GAP_H) * 0.5).clamp(280., 480.);
            self.left_pane.layout(width);
            self.translate.pane.layout(width);
            let max_rows = (((h - EXTRA - 24.) / LINE).floor() as usize).clamp(1, 12);
            let needed = self
                .left_pane
                .starts
                .len()
                .max(self.translate.pane.starts.len());
            let rows = needed.clamp(3, 12).min(max_rows);
            self.left_pane.visible = rows;
            self.translate.pane.visible = rows;
            let height = EXTRA + LINE * rows as f32;
            let total_w = width * 2. + GAP_H;
            let x = (self.selection.x + (self.selection.width - total_w) * 0.5)
                .clamp(12., (w - total_w - 12.).max(12.));
            let below = (self.selection.y + self.selection.height)
                .max(self.toolbar.y + self.toolbar.height)
                + 12.;
            let above = self.selection.y.min(self.toolbar.y) - height - 12.;
            let y = if below + height <= h - 12. {
                below
            } else if above >= 12. {
                above
            } else {
                ((h - height) * 0.5).clamp(12., (h - height - 12.).max(12.))
            };
            self.left_box = BoxF {
                x: x.round(),
                y: y.round(),
                width,
                height,
            };
            self.translate.arrow_box = BoxF {
                x: (x + width).round(),
                y: (y + (height - 34.) * 0.5).round(),
                width: GAP_H,
                height: 34.,
            };
            self.translate.right_box = BoxF {
                x: (x + width + GAP_H).round(),
                y: y.round(),
                width,
                height,
            };
        } else {
            let width = (w - 24.).clamp(260., 540.);
            self.left_pane.layout(width);
            self.translate.pane.layout(width);
            let avail_rows = (((h - 24. - GAP_V - EXTRA * 2.) / LINE).floor() as usize).max(2);
            let rows = self
                .left_pane
                .starts
                .len()
                .max(self.translate.pane.starts.len())
                .clamp(3, 6)
                .min(avail_rows / 2)
                .max(1);
            self.left_pane.visible = rows;
            self.translate.pane.visible = rows;
            let height = EXTRA + LINE * rows as f32;
            let total_h = height * 2. + GAP_V;
            let x = (self.selection.x + (self.selection.width - width) * 0.5)
                .clamp(12., (w - width - 12.).max(12.));
            let y = ((h - total_h) * 0.5).clamp(12., (h - total_h - 12.).max(12.));
            self.left_box = BoxF {
                x: x.round(),
                y: y.round(),
                width,
                height,
            };
            self.translate.arrow_box = BoxF {
                x: (x + (width - 34.) * 0.5).round(),
                y: (y + height).round(),
                width: 34.,
                height: GAP_V,
            };
            self.translate.right_box = BoxF {
                x: x.round(),
                y: (y + height + GAP_V).round(),
                width,
                height,
            };
        }
        self.recompute_bounds();
    }

    fn recompute_bounds(&mut self) {
        let mut union = self.left_box;
        let include = |acc: &mut BoxF, r: BoxF| {
            let l = acc.x.min(r.x);
            let t = acc.y.min(r.y);
            let right = (acc.x + acc.width).max(r.x + r.width);
            let bottom = (acc.y + acc.height).max(r.y + r.height);
            *acc = BoxF {
                x: l,
                y: t,
                width: right - l,
                height: bottom - t,
            };
        };
        if self.translate.enabled && (self.translate.expanded || self.translate.expand_anim.active())
        {
            // 始终包络目标右侧框，避免展开动画期间裁剪右边界或关闭按钮。
            let right = self.translate.right_box;
            include(&mut union, self.translate.arrow_box);
            include(&mut union, right);
            if let Some((kind, _)) = self.translate.lang_menu {
                include(&mut union, self.lang_menu_box(kind, right));
            }
        }
        let w = self.screen.0 as f32;
        let h = self.screen.1 as f32;
        let x = union.x.clamp(0., w);
        let y = union.y.clamp(0., h);
        self.bounds = BoxF {
            x,
            y,
            width: (union.x + union.width).clamp(x, w) - x,
            height: (union.y + union.height).clamp(y, h) - y,
        };
    }

    fn animated_right_box(&self, t: f32) -> BoxF {
        let mut b = self.translate.right_box;
        let offset = (1. - t) * 18.;
        if self.translate.horizontal {
            b.x -= offset;
        } else {
            b.y -= offset;
        }
        b
    }

    pub fn has_animation(&self) -> bool {
        if self.translate.expand_anim.active() {
            return true;
        }
        if matches!(self.translate.status, TransStatus::Loading(_)) {
            return true;
        }
        if let TransStatus::Ready { since, .. } = self.translate.status
            && since.elapsed().as_secs_f32() * 1000. < FADE_MS
        {
            return true;
        }
        if let Some((_, since)) = self.translate.lang_menu
            && since.elapsed().as_secs_f32() * 1000. < MENU_MS
        {
            return true;
        }
        false
    }

    fn anim_frame(&self) -> u64 {
        if self.has_animation() {
            self.revision.elapsed().as_millis() as u64 / 16
        } else {
            0
        }
    }

    pub fn translate_enabled(&self) -> bool {
        self.translate.enabled
    }

    pub fn translate_expanded(&self) -> bool {
        self.translate.enabled && self.translate.expanded
    }

    pub fn source_text(&self) -> &str {
        &self.reading.text
    }

    pub fn source_lang(&self) -> &str {
        &self.translate.source_lang
    }

    pub fn target_lang(&self) -> &str {
        &self.translate.target_lang
    }

    pub fn lang_menu_open(&self) -> bool {
        self.translate.lang_menu.is_some()
    }

    pub fn active_right(&self) -> bool {
        self.translate.active_right && self.translate_expanded()
    }

    pub fn close_lang_menu(&mut self) -> bool {
        if self.translate.lang_menu.take().is_some() {
            self.recompute_bounds();
            true
        } else {
            false
        }
    }

    pub fn open_translate(&mut self) {
        if !self.translate.enabled {
            return;
        }
        self.translate.expanded = true;
        self.translate.expand_anim.retarget(1., EXPAND_MS);
        self.relayout();
    }

    pub fn collapse_translate(&mut self) {
        self.translate.expanded = false;
        self.translate.active_right = false;
        self.translate.lang_menu = None;
        self.translate.expand_anim.retarget(0., EXPAND_MS);
        self.relayout();
    }

    pub fn set_translate_loading(&mut self) {
        self.open_translate();
        self.translate.status = TransStatus::Loading(Instant::now());
        self.recompute_bounds();
    }

    pub fn set_translate_result(
        &mut self,
        text: String,
        detected: Option<String>,
        fonts: &mut Fonts,
    ) {
        self.translate
            .pane
            .set_text(text, fonts, self.translate.right_box.width);
        self.translate.status = TransStatus::Ready {
            detected,
            since: Instant::now(),
        };
        self.recompute_bounds();
    }

    pub fn set_translate_error(&mut self, error: String) {
        self.translate.status = TransStatus::Error(error);
        self.recompute_bounds();
    }

    pub fn toggle_lang_menu(&mut self, kind: LangMenuKind) {
        if !self.translate_expanded() {
            return;
        }
        self.translate.lang_menu = match self.translate.lang_menu {
            Some((current, _)) if current == kind => None,
            _ => Some((kind, Instant::now())),
        };
        self.recompute_bounds();
    }

    /// 切换语言菜单选项，返回 `Some(true)` 表示目标语言变化、`Some(false)` 表示源语言变化。
    pub fn pick_lang_option(&mut self, index: usize) -> Option<bool> {
        let (kind, _) = self.translate.lang_menu.take()?;
        let code = match kind {
            LangMenuKind::Source if index == 0 => "auto".to_owned(),
            LangMenuKind::Source => self.translate.languages.get(index - 1)?.clone(),
            LangMenuKind::Target => self.translate.languages.get(index)?.clone(),
        };
        let is_target = kind == LangMenuKind::Target;
        if is_target {
            self.translate.target_lang = code;
        } else {
            self.translate.source_lang = code;
        }
        self.recompute_bounds();
        Some(is_target)
    }

    fn menu_items(&self, kind: LangMenuKind) -> Vec<String> {
        let mut items = Vec::with_capacity(self.translate.languages.len() + 1);
        if kind == LangMenuKind::Source {
            items.push("auto".to_owned());
        }
        items.extend(self.translate.languages.iter().cloned());
        items
    }

    fn lang_chip_rects(&self, r: BoxF) -> (BoxF, BoxF) {
        let target_w = 82.;
        let close_w = 32.;
        let retry_w = 30.;
        let right = r.x + r.width;
        let target = BoxF {
            x: right - close_w - retry_w - target_w - 14.,
            y: r.y + 9.,
            width: target_w,
            height: 28.,
        };
        let source_w = 70.;
        let source = BoxF {
            x: (target.x - source_w - 18.).max(r.x + 38.),
            y: r.y + 9.,
            width: source_w,
            height: 28.,
        };
        (source, target)
    }

    fn lang_menu_box(&self, kind: LangMenuKind, r: BoxF) -> BoxF {
        let (src, dst) = self.lang_chip_rects(r);
        let anchor = if kind == LangMenuKind::Source { src } else { dst };
        let items = self.menu_items(kind);
        let row_h = 28.;
        let height = (items.len() as f32 * row_h + 10.).min((self.screen.1 as f32 - 24.).max(40.));
        let width = 128.0_f32.min((self.screen.0 as f32 - 16.).max(80.));
        let x = anchor.x.clamp(8., (self.screen.0 as f32 - width - 8.).max(8.));
        let below = anchor.y + anchor.height + 4.;
        let y = if below + height <= self.screen.1 as f32 - 8. {
            below
        } else {
            (anchor.y - height - 4.).max(8.)
        };
        BoxF {
            x: x.round(),
            y: y.round(),
            width,
            height,
        }
    }

    pub fn copy_text(&self) -> &str {
        if self.active_right() {
            self.translate.pane.copy_text()
        } else {
            self.left_pane.copy_text()
        }
    }

    pub fn copy_left_text(&self) -> &str {
        self.left_pane.copy_text()
    }

    pub fn copy_right_text(&self) -> &str {
        self.translate.pane.copy_text()
    }

    pub fn select_all(&mut self) {
        if self.active_right() {
            self.translate.pane.select_all();
        } else {
            self.left_pane.select_all();
        }
        self.dragging = false;
    }

    pub fn toggle(&mut self) {
        if let Some(original) = &mut self.reading.original {
            std::mem::swap(original, &mut self.reading.text);
            self.raw = !self.raw;
            self.left_pane.text = self.reading.text.clone();
            self.left_pane.layout(self.left_box.width);
            self.revision = Instant::now();
        }
    }

    pub fn page(&mut self, direction: i32) {
        let pane = if self.active_right() {
            &mut self.translate.pane
        } else {
            &mut self.left_pane
        };
        pane.scroll(direction * pane.visible as i32);
    }

    pub fn scroll(&mut self, steps: i32) {
        let pane = if self.active_right() {
            &mut self.translate.pane
        } else {
            &mut self.left_pane
        };
        pane.scroll(steps);
    }

    pub fn scroll_at(&mut self, p: Point, steps: i32) {
        if self.translate_expanded() && self.translate.right_box.contains(p) {
            self.translate.pane.scroll(steps);
        } else {
            self.left_pane.scroll(steps);
        }
    }

    pub fn begin(&mut self, p: Point, extend: bool) {
        self.dragging = true;
        if self.translate_expanded() && self.translate.right_box.contains(p) {
            self.translate.active_right = true;
            self.translate.pane.begin(self.translate.right_box, p, extend);
        } else {
            self.translate.active_right = false;
            self.left_pane.begin(self.left_box, p, extend);
        }
    }

    pub fn drag(&mut self, p: Point) {
        if self.translate.active_right && self.translate_expanded() {
            self.translate.pane.drag(self.translate.right_box, p);
        } else {
            self.left_pane.drag(self.left_box, p);
        }
    }

    fn left_buttons(&self) -> [(Hit, BoxF); 4] {
        let b = self.left_box;
        let right = b.x + b.width;
        let bottom = b.y + b.height;
        let toggle_x = if self.translate.enabled && !self.translate.expanded {
            right - 152. - 62.
        } else {
            right - 152.
        };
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
                    x: toggle_x,
                    y: b.y + 8.,
                    width: 106.,
                    height: 30.,
                },
            ),
            (
                Hit::TranslateTrigger,
                BoxF {
                    x: right - 102.,
                    y: b.y + 9.,
                    width: 56.,
                    height: 28.,
                },
            ),
        ]
    }

    fn right_buttons(&self, r: BoxF) -> [(Hit, BoxF); 3] {
        let right = r.x + r.width;
        let bottom = r.y + r.height;
        [
            (
                Hit::TransClose,
                BoxF {
                    x: right - 38.,
                    y: r.y + 8.,
                    width: 30.,
                    height: 30.,
                },
            ),
            (
                Hit::TransRetry,
                BoxF {
                    x: right - 68.,
                    y: r.y + 8.,
                    width: 28.,
                    height: 30.,
                },
            ),
            (
                Hit::TransCopy,
                BoxF {
                    x: right - 126.,
                    y: bottom - 42.,
                    width: 112.,
                    height: 32.,
                },
            ),
        ]
    }

    pub fn hit(&self, p: Point) -> Option<Hit> {
        if self.translate_expanded() {
            if let Some((kind, _)) = self.translate.lang_menu {
                let menu = self.lang_menu_box(kind, self.translate.right_box);
                if menu.contains(p) {
                    let row = ((p.1 as f32 - menu.y - 5.) / 28.).floor() as isize;
                    let items = self.menu_items(kind);
                    if row >= 0 && (row as usize) < items.len() {
                        return Some(Hit::LangOption(row as usize));
                    }
                    return Some(Hit::Background);
                }
            }
            if self.translate.arrow_box.contains(p) {
                return Some(Hit::TranslateTrigger);
            }
            let r = self.translate.right_box;
            if r.contains(p) {
                let (src, dst) = self.lang_chip_rects(r);
                if src.contains(p) {
                    return Some(Hit::SourceLang);
                }
                if dst.contains(p) {
                    return Some(Hit::TargetLang);
                }
                for (action, rect) in self.right_buttons(r) {
                    if rect.contains(p) {
                        return Some(action);
                    }
                }
                let y = p.1 as f32 - r.y;
                return Some(if (TOP - 5. ..r.height - EXTRA + TOP + 5.).contains(&y) {
                    Hit::TransBody
                } else {
                    Hit::Background
                });
            }
        }
        let b = self.left_box;
        if !b.contains(p) {
            return None;
        }
        for (action, rect) in self.left_buttons() {
            if !rect.contains(p) {
                continue;
            }
            if action == Hit::Toggle && self.reading.original.is_none() {
                continue;
            }
            if action == Hit::TranslateTrigger
                && !(self.translate.enabled && !self.translate.expanded)
            {
                continue;
            }
            return Some(action);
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
            self.left_pane.first,
            self.left_pane.anchor,
            self.left_pane.focus,
            self.translate.pane.first,
            self.translate.pane.anchor,
            self.translate.pane.focus,
            self.anim_frame(),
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
        let graphite = ui.hud.uses_graphite(dark);
        let pal = UiPalette::for_hud(&ui.hud, dark);
        let theme_accent = ui.hud.selection_border(dark);
        let accent = if graphite || sharp {
            theme_accent
        } else if dark {
            [131, 226, 192, 255]
        } else {
            [24, 119, 93, 255]
        };
        // 标题图标沿用复制操作的柔绿色，交互控件仍使用面板强调色。
        let title_icon = if graphite {
            super::GRAPHITE_GREEN
        } else {
            accent
        };
        let highlight = if graphite {
            [51, 76, 100, 255]
        } else if sharp {
            [
                theme_accent[0],
                theme_accent[1],
                theme_accent[2],
                if dark { 76 } else { 52 },
            ]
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
        let copy_ink = if sharp {
            [255, 255, 255, 255]
        } else {
            pal.snapped_text
        };
        let (sharp_bg, sharp_sub_bg, sharp_hover, sharp_border) = if dark {
            (
                [37, 39, 43, 255],
                [30, 32, 36, 255],
                [52, 56, 64, 255],
                [66, 71, 80, 255],
            )
        } else {
            (
                [248, 249, 250, 255],
                [241, 243, 246, 255],
                [228, 236, 247, 255],
                [196, 202, 210, 255],
            )
        };

        // 1. 左侧 OCR 原文面板
        let b = self.left_box;
        ui.hud
            .draw_panel(bytes, size, transform, b, rad(15.), dark, backdrop)?;
        {
            let mut p = painter(bytes, size, transform)?;
            let right = b.x + b.width;
            let bottom = b.y + b.height;
            let left = b.x + PAD;
            let selected = self.left_pane.selection();
            p.icon(
                "ocr",
                BoxF {
                    x: left,
                    y: b.y + 14.,
                    width: 18.,
                    height: 18.,
                },
                title_icon,
            );
            if b.width > 300. {
                p.text(fonts, "识别结果", left + 26., b.y + 13., 14., pal.ink);
            }
            for y in [b.y + 46., bottom - 52.] {
                p.line((left, y), (right - PAD, y), pal.divider, 1.);
            }
            self.left_pane
                .draw_rows(&mut p, fonts, b, 1., pal.ink, highlight, pal.scrollbar, rad);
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
            for (action, r) in self.left_buttons() {
                let hover = r.contains(pointer);
                let muted = if hover { pal.hover_muted } else { pal.muted };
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
                        p.icon("cancle", r.inset(7.), muted);
                    }
                    Hit::Toggle if self.reading.original.is_some() => {
                        if hover {
                            p.rect(r, rad(8.), pal.hover_bg);
                        }
                        p.text(fonts, "合并断行", r.x + 6., r.y + 6., 13., muted);
                        let x = r.x + 68.;
                        p.rect(
                            BoxF {
                                x,
                                y: r.y + 7.,
                                width: 30.,
                                height: 16.,
                            },
                            rad(8.),
                            if self.raw { pal.switch_off } else { accent },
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
                    Hit::TranslateTrigger
                        if self.translate.enabled && !self.translate.expanded =>
                    {
                        if sharp {
                            p.rect(r, 0., if hover { sharp_hover } else { sharp_sub_bg });
                            p.border(
                                r.inset(0.5),
                                0.,
                                if hover { accent } else { sharp_border },
                                1.,
                            );
                        } else {
                            p.rect(
                                r,
                                rad(8.),
                                if graphite {
                                    if hover { pal.hover_bg } else { pal.control }
                                } else if hover {
                                    scale_alpha(accent, 0.25)
                                } else {
                                    scale_alpha(accent, 0.14)
                                },
                            );
                        }
                        p.icon(
                            "translate",
                            BoxF {
                                x: r.x + 8.,
                                y: r.y + 6.,
                                width: 16.,
                                height: 16.,
                            },
                            accent,
                        );
                        p.text(fonts, "译", r.x + 30., r.y + 5.5, 13., accent);
                    }
                    _ => {}
                }
            }
        }

        // 2. 中间箭头与右侧翻译面板
        let expand_t = self.translate.expand_anim.value();
        if self.translate.enabled && (self.translate.expanded || expand_t > 0.01) {
            let r = self.animated_right_box(expand_t);
            ui.hud
                .draw_panel(bytes, size, transform, r, rad(15.), dark, backdrop)?;
            let mut p = painter(bytes, size, transform)?;

            // 中间连接箭头（加载时呼吸脉动）
            let ab = self.translate.arrow_box;
            let pulse = if let TransStatus::Loading(since) = self.translate.status {
                0.55 + 0.45 * (since.elapsed().as_secs_f32() * 6.0).sin().abs()
            } else {
                1.0
            };
            let arrow_hover = ab.contains(pointer);
            let arrow_pill = ab.centered(30.);
            if graphite {
                // 箭头位于两个面板的间隙，不能依赖截图本身提供对比度。
                let (bg, rim) = if arrow_hover {
                    ([35, 54, 74, 250], accent)
                } else {
                    ([26, 28, 31, 246], [105, 127, 148, 255])
                };
                p.rect(arrow_pill, rad(15.), scale_alpha(bg, expand_t));
                p.border(
                    arrow_pill.inset(0.5),
                    rad(14.5),
                    scale_alpha(rim, expand_t),
                    1.,
                );
            } else if sharp {
                p.rect(
                    arrow_pill,
                    0.,
                    scale_alpha(if arrow_hover { sharp_hover } else { sharp_bg }, expand_t),
                );
                p.border(
                    arrow_pill.inset(0.5),
                    0.,
                    scale_alpha(if arrow_hover { accent } else { sharp_border }, expand_t),
                    1.,
                );
            } else {
                p.rect(
                    arrow_pill,
                    rad(15.),
                    scale_alpha(
                        if arrow_hover {
                            pal.hover_bg
                        } else {
                            [accent[0], accent[1], accent[2], 32]
                        },
                        expand_t,
                    ),
                );
            }
            p.icon(
                if self.translate.horizontal {
                    "arrow-right"
                } else {
                    "arrow-down"
                },
                arrow_pill.inset(6.),
                scale_alpha(accent, expand_t * pulse),
            );

            // 右侧翻译框内容
            let right = r.x + r.width;
            let bottom = r.y + r.height;
            let left = r.x + PAD;
            p.icon(
                "translate",
                BoxF {
                    x: left,
                    y: r.y + 14.,
                    width: 18.,
                    height: 18.,
                },
                scale_alpha(title_icon, expand_t),
            );

            let (src_chip, dst_chip) = self.lang_chip_rects(r);
            let fit_chip_label = |fonts: &mut Fonts, label: &str, max_w: f32| -> String {
                if fonts.measure(label, 12., f32::INFINITY).0 <= max_w {
                    return label.to_owned();
                }
                let mut out = String::new();
                for ch in label.chars() {
                    let mut next = out.clone();
                    next.push(ch);
                    if fonts.measure(&next, 12., f32::INFINITY).0 > max_w {
                        break;
                    }
                    out = next;
                }
                if out.is_empty() {
                    label.chars().take(1).collect()
                } else {
                    out
                }
            };
            let draw_chip = |p: &mut super::Painter<'_>,
                             fonts: &mut Fonts,
                             rect: BoxF,
                             label: String,
                             active: bool| {
                let hover = rect.contains(pointer);
                if sharp {
                    p.rect(
                        rect,
                        0.,
                        scale_alpha(
                            if active || hover {
                                sharp_hover
                            } else {
                                sharp_sub_bg
                            },
                            expand_t,
                        ),
                    );
                    p.border(
                        rect.inset(0.5),
                        0.,
                        scale_alpha(if active { accent } else { sharp_border }, expand_t),
                        1.,
                    );
                } else {
                    p.rect(
                        rect,
                        rad(7.),
                        scale_alpha(
                            if active && graphite {
                                super::GRAPHITE_TINT
                            } else if active || hover {
                                pal.hover_bg
                            } else {
                                pal.control
                            },
                            expand_t,
                        ),
                    );
                }
                let shown = fit_chip_label(fonts, &label, (rect.width - 14.).max(24.));
                p.text(
                    fonts,
                    &shown,
                    rect.x + 7.,
                    rect.y + 6.,
                    12.,
                    scale_alpha(if active { accent } else { pal.ink }, expand_t),
                );
            };
            let src_label = match &self.translate.status {
                TransStatus::Ready {
                    detected: Some(d), ..
                } if self.translate.source_lang == "auto" => language_short(d),
                _ => language_short(&self.translate.source_lang),
            };
            let dst_label = language_short(&self.translate.target_lang);
            draw_chip(
                &mut p,
                fonts,
                src_chip,
                src_label,
                matches!(self.translate.lang_menu, Some((LangMenuKind::Source, _))),
            );
            p.icon(
                "arrow-right",
                BoxF {
                    x: src_chip.x + src_chip.width + 2.,
                    y: src_chip.y + 7.,
                    width: 14.,
                    height: 14.,
                },
                scale_alpha(pal.muted, expand_t),
            );
            draw_chip(
                &mut p,
                fonts,
                dst_chip,
                dst_label,
                matches!(self.translate.lang_menu, Some((LangMenuKind::Target, _))),
            );

            for y in [r.y + 46., bottom - 52.] {
                p.line(
                    (left, y),
                    (right - PAD, y),
                    scale_alpha(pal.divider, expand_t),
                    1.,
                );
            }

            // 正文区：Idle / Loading 动画 / Ready 淡入 / Error
            match &self.translate.status {
                TransStatus::Idle => {
                    p.text(
                        fonts,
                        "点击箭头开始翻译",
                        left,
                        r.y + TOP + 4.,
                        13.5,
                        scale_alpha(pal.muted, expand_t),
                    );
                }
                TransStatus::Loading(since) => {
                    let secs = since.elapsed().as_secs_f32();
                    // 三个波浪跳动圆点
                    for i in 0..3 {
                        let phase = (secs * 5.2 - i as f32 * 0.55).sin();
                        let lift = phase.max(0.) * 5.0;
                        let dot_a = 0.45 + 0.55 * phase.max(0.);
                        p.rect(
                            BoxF {
                                x: left + i as f32 * 12.,
                                y: r.y + TOP + 8. - lift,
                                width: 6.,
                                height: 6.,
                            },
                            rad(3.),
                            scale_alpha(accent, expand_t * dot_a),
                        );
                    }
                    p.text(
                        fonts,
                        "正在翻译…",
                        left + 44.,
                        r.y + TOP + 1.,
                        13.5,
                        scale_alpha(pal.muted, expand_t),
                    );
                    // 三条带扫光高光的骨架条
                    let bar_w = (r.width - 2. * PAD).max(60.);
                    let shimmer = (secs * 1.3).fract();
                    for (idx, frac) in [0.92f32, 0.78, 0.56].iter().enumerate() {
                        let by = r.y + TOP + 30. + idx as f32 * 18.;
                        if by + 10. > bottom - 56. {
                            break;
                        }
                        let bw = bar_w * frac;
                        p.rect(
                            BoxF {
                                x: left,
                                y: by,
                                width: bw,
                                height: 9.,
                            },
                            rad(4.),
                            scale_alpha(pal.control, expand_t),
                        );
                        let sw = (bw * 0.32).max(24.);
                        let sx = left + (bw - sw) * shimmer;
                        p.rect(
                            BoxF {
                                x: sx,
                                y: by,
                                width: sw,
                                height: 9.,
                            },
                            rad(4.),
                            scale_alpha(accent, expand_t * 0.22),
                        );
                    }
                }
                TransStatus::Ready { since, .. } => {
                    let fade = ease_out_cubic(
                        (since.elapsed().as_secs_f32() * 1000. / FADE_MS).clamp(0., 1.),
                    );
                    self.translate.pane.draw_rows(
                        &mut p,
                        fonts,
                        r,
                        expand_t * fade,
                        pal.ink,
                        highlight,
                        pal.scrollbar,
                        rad,
                    );
                }
                TransStatus::Error(err) => {
                    p.text(
                        fonts,
                        "翻译失败",
                        left,
                        r.y + TOP + 2.,
                        13.5,
                        scale_alpha(pal.error, expand_t),
                    );
                    let short: String = err.chars().take(42).collect();
                    p.text(
                        fonts,
                        &short,
                        left,
                        r.y + TOP + 26.,
                        12.,
                        scale_alpha(pal.muted, expand_t),
                    );
                }
            }

            let selected_r = self.translate.pane.selection();
            if r.width > 300. {
                p.text(
                    fonts,
                    if selected_r.is_empty() {
                        "拖选译文"
                    } else {
                        "Ctrl+C 复制选中译文"
                    },
                    left,
                    bottom - 35.,
                    12.,
                    scale_alpha(pal.muted, expand_t),
                );
            }
            for (action, br) in self.right_buttons(r) {
                let hover = br.contains(pointer);
                let muted = if hover { pal.hover_muted } else { pal.muted };
                match action {
                    Hit::TransClose => {
                        if hover {
                            p.rect(br, rad(8.), scale_alpha(pal.hover_bg, expand_t));
                        }
                        p.icon("cancle", br.inset(7.), scale_alpha(muted, expand_t));
                    }
                    Hit::TransRetry => {
                        if hover {
                            p.rect(br, rad(8.), scale_alpha(pal.hover_bg, expand_t));
                        }
                        p.icon("reload", br.inset(6.), scale_alpha(muted, expand_t));
                    }
                    Hit::TransCopy => {
                        p.rect(br, rad(9.), scale_alpha(copy_bg(hover), expand_t));
                        p.icon(
                            "copy",
                            BoxF {
                                width: 16.,
                                x: br.x + 12.,
                                ..br.inset(8.)
                            },
                            scale_alpha(copy_ink, expand_t),
                        );
                        p.text(
                            fonts,
                            if selected_r.is_empty() {
                                "复制译文"
                            } else {
                                "复制选中"
                            },
                            br.x + 35.,
                            br.y + 6.5,
                            14.,
                            scale_alpha(copy_ink, expand_t),
                        );
                    }
                    _ => {}
                }
            }

            // 语言下拉菜单（带高度+透明度展开动画）
            if let Some((kind, since)) = self.translate.lang_menu {
                let mut menu = self.lang_menu_box(kind, r);
                let mt = ease_out_cubic(
                    (since.elapsed().as_secs_f32() * 1000. / MENU_MS).clamp(0., 1.),
                );
                menu.height = (menu.height * mt).max(16.);
                let _ = p;
                ui.hud.draw_panel(bytes, size, transform, menu, rad(10.), dark, backdrop)?;
                let mut p = painter(bytes, size, transform)?;
                let items = self.menu_items(kind);
                let current_code = if kind == LangMenuKind::Source {
                    &self.translate.source_lang
                } else {
                    &self.translate.target_lang
                };
                for (i, code) in items.iter().enumerate() {
                    let row_y = menu.y + 5. + i as f32 * 28.;
                    if row_y + 24. > menu.y + menu.height {
                        break;
                    }
                    let row_rect = BoxF {
                        x: menu.x + 5.,
                        y: row_y,
                        width: menu.width - 10.,
                        height: 26.,
                    };
                    let selected_lang = code == current_code;
                    let hover = row_rect.contains(pointer);
                    if selected_lang || hover {
                        p.rect(
                            row_rect,
                            rad(6.),
                            scale_alpha(
                                if selected_lang && graphite {
                                    super::GRAPHITE_TINT
                                } else if selected_lang {
                                    scale_alpha(accent, 0.22)
                                } else {
                                    pal.hover_bg
                                },
                                mt,
                            ),
                        );
                    }
                    p.text(
                        fonts,
                        &language_label(code),
                        row_rect.x + 8.,
                        row_rect.y + 5.,
                        12.5,
                        scale_alpha(if selected_lang { accent } else { pal.ink }, mt),
                    );
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::OcrCommand;

    fn panel(text: String, original: Option<String>) -> Panel {
        Panel::new(
            Reading { text, original },
            &mut Fonts::new(),
            (900, 600),
            BoxF::default(),
            BoxF::default(),
        )
    }

    fn enabled_cfg(auto: bool) -> TranslateConfig {
        TranslateConfig {
            command: Some(OcrCommand::Shell("cat".into())),
            auto_translate: auto,
            ..Default::default()
        }
    }

    #[test]
    fn visual_wrap_never_adds_clipboard_breaks() {
        let text = "连续的中文 ABC repeated words ".repeat(30);
        let mut panel = panel(text.clone(), Some("原始\n文本".into()));
        assert!(panel.left_pane.starts.len() > panel.left_pane.visible);
        let x = panel.left_box.x + PAD;
        let y = panel.left_box.y + TOP + LINE / 2.;
        let end = panel.left_pane.row(1).end;
        panel.begin(((x + 505.) as f64, (y + LINE) as f64), false);
        panel.drag((x as f64, y as f64));
        assert_eq!(panel.copy_text(), &text[..end]);
        panel.page(1);
        assert!(panel.left_pane.first > 0);
        panel.select_all();
        assert_eq!(panel.copy_text(), text);
        panel.toggle();
        assert_eq!(panel.left_pane.first, 0);
        assert_eq!(panel.copy_text(), "原始\n文本");
        panel.toggle();
        assert_eq!(panel.copy_text(), text);
    }

    #[test]
    fn scroll_and_extend_across_empty_lines() {
        let mut panel = panel("甲\n\n乙\n".repeat(10), None);
        let x = f64::from(panel.left_box.x + PAD);
        let y = f64::from(panel.left_box.y + TOP + LINE / 2.);
        panel.begin((x, y), false);
        panel.scroll(i32::MAX);
        assert_eq!(
            panel.left_pane.first + panel.left_pane.visible,
            panel.left_pane.starts.len()
        );
        panel.begin(
            (
                x + 100.,
                y + f64::from(LINE) * (panel.left_pane.visible - 2) as f64,
            ),
            true,
        );
        assert_eq!(panel.copy_text(), panel.reading.text.trim_end());
        panel.scroll(i32::MIN);
        assert_eq!(panel.left_pane.first, 0);
    }

    #[test]
    fn dual_panel_respects_disabled_manual_and_auto_modes() {
        let mut fonts = Fonts::new();
        // 未启用翻译：无翻译按钮，不展开
        let disabled = panel("Hello".into(), None);
        assert!(!disabled.translate_enabled());
        assert!(!disabled.translate_expanded());

        // 手动模式：初始单框，顶栏有触发按钮
        let cfg = enabled_cfg(false);
        let mut manual = Panel::new_with_translate(
            Reading {
                text: "Hello world".into(),
                original: None,
            },
            Some(&cfg),
            &mut fonts,
            (1200, 720),
            BoxF::default(),
            BoxF::default(),
        );
        assert!(manual.translate_enabled());
        assert!(!manual.translate_expanded());
        manual.open_translate();
        assert!(manual.translate_expanded());
        assert!(manual.translate.horizontal);
        manual.set_translate_result("你好世界".into(), Some("en".into()), &mut fonts);

        // 语言下拉菜单切换目标语言
        manual.toggle_lang_menu(LangMenuKind::Target);
        assert!(manual.lang_menu_open());
        assert_eq!(manual.pick_lang_option(2), Some(true));
        assert_eq!(manual.target_lang(), "ja");
        assert!(!manual.lang_menu_open());

        // 窄屏自动切换垂直双联
        let auto_cfg = enabled_cfg(true);
        let narrow = Panel::new_with_translate(
            Reading {
                text: "Hello".into(),
                original: None,
            },
            Some(&auto_cfg),
            &mut fonts,
            (640, 800),
            BoxF::default(),
            BoxF::default(),
        );
        assert!(narrow.translate_expanded());
        assert!(!narrow.translate.horizontal);
    }

    #[test]
    fn default_titles_stay_green_when_translation_controls_use_blue() {
        let mut fonts = Fonts::new();
        let mut panel = Panel::new_with_translate(
            Reading {
                text: "Hello".into(),
                original: None,
            },
            Some(&enabled_cfg(true)),
            &mut fonts,
            (1200, 720),
            BoxF::default(),
            BoxF::default(),
        );
        panel.set_translate_result("你好".into(), Some("en".into()), &mut fonts);
        panel.translate.expand_anim = AnimProgress::settled(1.);
        let mut pixels = vec![0; 1200 * 720 * 4];
        for dark in [false, true] {
            pixels.fill(0);
            let ui = EditorUi {
                dark,
                ..Default::default()
            };
            panel
                .draw(
                    &mut pixels,
                    (1200, 720),
                    Transform::identity(),
                    &ui,
                    &mut fonts,
                    None,
                )
                .unwrap();
            let contains = |b: BoxF, color: [u8; 4]| {
                (b.y as usize..(b.y + b.height) as usize).any(|y| {
                    (b.x as usize..(b.x + b.width) as usize).any(|x| {
                        let i = 4 * (y * 1200 + x);
                        pixels[i..i + 4] == color
                    })
                })
            };
            let green = if dark {
                [142, 204, 171, 255]
            } else {
                [24, 119, 93, 255]
            };
            for b in [panel.left_box, panel.translate.right_box] {
                let icon = BoxF {
                    x: b.x + PAD,
                    y: b.y + 14.,
                    width: 18.,
                    height: 18.,
                };
                assert!(contains(icon, green), "dark={dark}, icon={icon:?}");
            }
            let arrow = if dark {
                ui.hud.selection_border(dark)
            } else {
                green
            };
            assert!(contains(panel.translate.arrow_box, arrow), "dark={dark}");
        }
    }

    #[test]
    fn snipaste_dual_panel_bounds_and_rendering_cover_both_panes() {
        let mut fonts = Fonts::new();
        let cfg = enabled_cfg(true);
        let mut panel = Panel::new_with_translate(
            Reading {
                text: "Hello world".into(),
                original: None,
            },
            Some(&cfg),
            &mut fonts,
            (1280, 800),
            BoxF {
                x: 80.,
                y: 80.,
                width: 600.,
                height: 240.,
            },
            BoxF {
                x: 80.,
                y: 332.,
                width: 520.,
                height: 44.,
            },
        );
        panel.set_translate_result("你好世界".into(), Some("en".into()), &mut fonts);
        panel.toggle_lang_menu(LangMenuKind::Target);

        // 展开动画初始阶段 bounds 也必须包络完整右侧翻译框，防止裁剪右边框与关闭按钮。
        let rb = panel.translate.right_box;
        let ab = panel.translate.arrow_box;
        assert!(panel.bounds.x <= panel.left_box.x);
        assert!(panel.bounds.x + panel.bounds.width >= rb.x + rb.width - 0.5);
        assert!(panel.bounds.x <= ab.x && panel.bounds.x + panel.bounds.width >= ab.x + ab.width);

        // 动画落定后用 Snipaste 插件（若已编译）在浅色与深色模式下渲染验证。
        panel.translate.expand_anim = AnimProgress::settled(1.);
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let candidates = [
            manifest.join("target/release/themes/snipaste/libbabry_hud.so"),
            manifest.join("themes/snipaste/target/release/libbabry_hud.so"),
        ];
        let Some(so_path) = candidates.into_iter().find(|p| p.is_file()) else {
            return;
        };
        let hud = crate::hud::LoadedHud::load_from_path(&so_path).expect("load snipaste hud");
        assert!(hud.is_sharp());

        let has_ink = |bytes: &[u8], w: u32, rect: BoxF| -> bool {
            let x0 = rect.x.max(0.) as u32;
            let y0 = rect.y.max(0.) as u32;
            let x1 = ((rect.x + rect.width).ceil() as u32).min(w);
            let y1 = ((rect.y + rect.height).ceil() as u32).min((bytes.len() / (w as usize * 4)) as u32);
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * w + x) * 4) as usize;
                    if bytes[i + 3] > 0 {
                        return true;
                    }
                }
            }
            false
        };

        for dark in [false, true] {
            let ui = EditorUi {
                dark,
                hud: hud.clone(),
                ..Default::default()
            };
            let (w, h) = (1280u32, 800u32);
            let mut bytes = vec![0u8; (w * h * 4) as usize];
            panel
                .draw(&mut bytes, (w, h), Transform::identity(), &ui, &mut fonts, None)
                .expect("draw snipaste dual panel");
            assert!(has_ink(&bytes, w, panel.left_box));
            assert!(has_ink(&bytes, w, ab));
            assert!(has_ink(&bytes, w, rb));
            let right_edge = BoxF {
                x: rb.x + rb.width - 3.,
                y: rb.y + 8.,
                width: 3.,
                height: rb.height - 16.,
            };
            assert!(has_ink(&bytes, w, right_edge));
            let menu = panel.lang_menu_box(LangMenuKind::Target, rb);
            assert!(has_ink(&bytes, w, menu));
        }
    }
}
