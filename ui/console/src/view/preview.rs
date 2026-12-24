//! 滑块负责记录手柄的屏幕位置，气泡在滚动区外绘制，不参与布局和命中测试。
use super::Center;
use crate::{
    artwork::{PreviewRenderer, PreviewSpec},
    bubble::{Anchor, Picture, Placement, PreviewBubble},
    design::{Theme, hot, rad},
    settings::NAMES,
};
use babry::config::ToolSizeConfig;
use gpui::{
    App, Bounds, Context, Div, MouseButton, MouseEvent, MouseExitEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Stateful, Task, Window, canvas, fill, point, prelude::*, px, rgb,
    size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

#[derive(Clone, Copy)]
struct Track {
    start: Pixels,
    width: Pixels,
    thumb: Point<Pixels>,
}

impl Track {
    fn new(b: Bounds<Pixels>, r: ToolSizeConfig) -> Self {
        let inset = px(8.);
        let start = b.left() + inset;
        let width = (b.size.width - inset * 2.).max(px(1.));
        let fraction = (r.default - r.min) as f32 / (r.max - r.min).max(1) as f32;
        Self {
            start,
            width,
            thumb: point(start + width * fraction, b.center().y),
        }
    }

    fn value(self, x: Pixels, r: ToolSizeConfig) -> u32 {
        let f = ((x - self.start) / self.width).clamp(0., 1.);
        r.min + ((r.max - r.min) as f32 * f).round() as u32
    }

    fn hit(self, p: Point<Pixels>) -> bool {
        let delta = p - self.thumb;
        f32::from(delta.x).hypot(delta.y.into()) <= 7.
    }

    fn paint(self, w: &mut Window, t: Theme) {
        let y = self.thumb.y;
        let bar = |width| Bounds::new(point(self.start, y - px(1.5)), size(width, px(3.)));
        w.paint_quad(fill(bar(self.width), rgb(t.control)).corner_radii(rad(2.)));
        if self.thumb.x > self.start {
            w.paint_quad(fill(bar(self.thumb.x - self.start), rgb(t.accent)).corner_radii(rad(2.)));
        }
        // 沿用控件的焦点样式，将前景色绘制在手柄上，整条滑轨不再描边。
        let focus = w.text_style().color;
        let knob = |width: f32, height: f32| {
            let half = point(px(width * 0.5), px(height * 0.5));
            Bounds::new(self.thumb - half, size(px(width), px(height)))
        };
        let sharp = crate::design::is_sharp();
        let (width, height) = if sharp { (8., 14.) } else { (12., 12.) };
        w.paint_quad(
            fill(knob(width + 6., height + 6.), focus.opacity(0.24)).corner_radii(rad(9.)),
        );
        w.paint_quad(
            fill(knob(width, height), rgb(t.surface).blend(focus.to_rgb()))
                .corner_radii(rad(6.))
                .border_widths(px(2.))
                .border_color(rgb(t.accent)),
        );
        let center = if sharp { knob(2., 6.) } else { knob(4., 4.) };
        w.paint_quad(fill(center, rgb(t.surface)).corner_radii(rad(2.)));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Adjustment {
    Keyboard,
    Stepper,
    Range,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum Mode {
    #[default]
    Hidden,
    Waiting,
    Hover,
    Drag,
    Brief(Adjustment),
    // 松开时指针往往仍在手柄上。移开后再允许下一次悬停。
    Released,
}

impl Mode {
    fn visible(self) -> bool {
        matches!(self, Self::Hover | Self::Drag | Self::Brief(_))
    }

    fn pointer(self, hit: bool) -> Self {
        match (self, hit) {
            (Self::Hidden, true) => Self::Waiting,
            (Self::Waiting | Self::Hover | Self::Released, false) => Self::Hidden,
            _ => self,
        }
    }
}

#[derive(Default)]
pub(super) struct Preview {
    track: Rc<Cell<Option<Track>>>,
    mode: Mode,
    timer: Option<Task<()>>,
    cache: Rc<RefCell<Cache>>,
}

impl Preview {
    pub(super) fn clear(&mut self) {
        self.timer = None;
        self.mode = Mode::Hidden;
        self.track.set(None);
        self.cache.borrow_mut().renderer = PreviewRenderer::default();
    }

    pub(super) fn adjust(&mut self, source: Adjustment, cx: &mut Context<Center>) {
        if self.mode != Mode::Drag {
            self.show(Mode::Brief(source), cx);
        }
    }

    fn show(&mut self, mode: Mode, cx: &mut Context<Center>) {
        if mode == self.mode && !matches!(mode, Mode::Brief(_)) {
            return;
        }
        if mode.visible() != self.mode.visible() {
            cx.notify();
        }
        self.mode = mode;
        // GPUI 在 Task 被替换时取消旧任务，连续微调只保留最后一次的关闭时间。
        self.timer = None;
        let (delay, next) = match mode {
            Mode::Waiting => (300, Mode::Hover),
            Mode::Brief(_) => (1200, Mode::Hidden),
            _ => return,
        };
        self.timer = Some(cx.spawn(async move |this, cx| {
            smol::Timer::after(Duration::from_millis(delay)).await;
            let _ = this.update(cx, |s, cx| {
                if s.preview.mode == mode {
                    s.preview.mode = next;
                    cx.notify();
                }
            });
        }));
    }
}

// 窗口级捕获使拖出滑轨后的移动与松手仍然有效，不拦截实际控件事件。
fn capture<E: MouseEvent>(w: &mut Window, listen: impl Fn(&E, &mut Window, &mut App) + 'static) {
    w.on_mouse_event(move |e, phase, w, cx| {
        if phase.capture() {
            listen(e, w, cx);
        }
    });
}

impl Center {
    fn slide(&mut self, x: Pixels, cx: &mut Context<Self>) {
        if let (Some(track), Ok(p)) = (self.preview.track.get(), &mut self.model) {
            let r = crate::settings::range(&mut p.draft.tools, NAMES[self.tool].0);
            let n = track.value(x, *r);
            if n != r.default {
                r.default = n;
                self.changed(cx);
            }
        }
    }

    pub(super) fn slider(&self, r: ToolSizeConfig, t: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let anchor = self.preview.track.clone();
        let moved = cx.listener(|s, e: &MouseMoveEvent, _, cx| {
            if s.preview.mode == Mode::Drag {
                if e.pressed_button == Some(MouseButton::Left) {
                    s.slide(e.position.x, cx);
                } else {
                    s.preview.show(Mode::Released, cx);
                }
            } else {
                let hit = e.pressed_button.is_none()
                    && s.preview
                        .track
                        .get()
                        .is_some_and(|track| track.hit(e.position));
                // 移动鼠标不延长键盘或加减按钮的短显时间。
                let next = s.preview.mode.pointer(hit);
                if next != s.preview.mode {
                    s.preview.show(next, cx);
                }
            }
        });
        let released = cx.listener(|s, e: &MouseUpEvent, _, cx| {
            if e.button == MouseButton::Left && s.preview.mode == Mode::Drag {
                s.preview.show(Mode::Released, cx);
            }
        });
        let scrolled = cx.listener(|s, _: &gpui::ScrollWheelEvent, _, cx| {
            if matches!(s.preview.mode, Mode::Hover | Mode::Waiting) {
                s.preview.show(Mode::Hidden, cx);
            }
        });
        let exited = cx.listener(|s, _: &MouseExitEvent, _, cx| s.preview.show(Mode::Hidden, cx));
        let track = canvas(
            move |b, w, _| {
                let track = Track::new(b, r);
                anchor.set(
                    w.content_mask()
                        .bounds
                        .contains(&track.thumb)
                        .then_some(track),
                );
                track
            },
            move |_, track, w, _| {
                track.paint(w, t);
                capture(w, moved);
                capture(w, released);
                capture(w, exited);
                capture(w, scrolled);
            },
        )
        .size_full();
        hot("default-slider", t)
            .text_color(gpui::transparent_black())
            .focus(move |s| s.text_color(rgb(t.accent)))
            .h(px(22.))
            .w_full()
            .rounded(rad(5.))
            .child(track)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &gpui::MouseDownEvent, _, cx| {
                    s.preview.show(Mode::Drag, cx);
                    s.slide(e.position.x, cx);
                }),
            )
            .on_key_down(cx.listener(|s, e: &gpui::KeyDownEvent, _, cx| {
                let step = match e.keystroke.key.as_str() {
                    "left" | "down" => -1,
                    "right" | "up" => 1,
                    _ => return,
                };
                s.adjust(super::Field::Default, step, Adjustment::Keyboard, cx);
                cx.stop_propagation();
            }))
    }

    pub(super) fn preview_layer(&self, w: &mut Window, t: Theme) -> Option<impl IntoElement> {
        if !self.preview.mode.visible() {
            self.preview.cache.borrow_mut().release(w);
            return None;
        }
        let draft = &self.model.as_ref().ok()?.draft;
        let ui_scale = w.scale_factor();
        // X11 原生截图的逻辑与物理尺寸相同，Xft.dpi 只改变工作台的布局。
        let mark_scale = if babry::clipboard::x11_session() {
            1.
        } else {
            ui_scale
        };
        let spec = PreviewSpec {
            key: NAMES[self.tool].0,
            tools: draft.tools,
            font: draft.font.clone(),
            ui_scale,
            mark_scale,
            // 样张底图、擦除区域与断边使用同一底色，避免出现内嵌矩形。
            theme: Theme {
                surface: t.preview_surface,
                ..t
            },
        };
        let cache = self.preview.cache.clone();
        let placement = match self.preview.mode {
            // 范围按钮在滑轨下方，默认值按钮在上方。气泡避开当前正在操作的行。
            Mode::Brief(Adjustment::Range) => Placement::Above,
            Mode::Brief(Adjustment::Stepper) => Placement::PreferBelow {
                reserve_above: px(36.),
            },
            _ => Placement::Auto,
        };
        let anchor = self.preview.track.clone();
        // 读取本帧预布局后的手柄位置，滚动或缩放时不使用上一次布局的坐标。
        Some(
            canvas(
                |_, _, _| (),
                move |_, _, w, cx| {
                    let mut cache = cache.borrow_mut();
                    if let Some(track) = anchor.get() {
                        let anchor = Anchor {
                            point: track.thumb,
                            placement,
                        };
                        cache.paint(spec, anchor, w, cx);
                    } else {
                        cache.release(w);
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
    }
}

#[derive(Default)]
struct Cache {
    renderer: PreviewRenderer,
    last: Option<(PreviewSpec, (u32, u32), Picture)>,
}

impl Cache {
    fn release(&mut self, w: &mut Window) {
        if let Some((_, _, old)) = self.last.take() {
            let _ = w.drop_image(old.image);
        }
    }

    fn paint(&mut self, spec: PreviewSpec, anchor: Anchor, w: &mut Window, cx: &mut App) {
        let limit = anchor.available(w.viewport_size(), spec.ui_scale);
        let style = spec.theme.preview();
        let mut label = spec.label();
        if !self
            .last
            .as_ref()
            .is_some_and(|(old, size, _)| old == &spec && *size == limit)
        {
            self.release(w);
            if let Ok(sample) = self.renderer.render(&spec, limit)
                && let Some(picture) = Picture::from_sample(sample, spec.ui_scale)
            {
                self.last = Some((spec, limit, picture));
            }
        }
        let picture = self.last.as_ref().map(|(_, _, p)| p);
        if picture.is_none() {
            label.push_str(" · 样张暂不可用");
        }
        let bubble = PreviewBubble {
            label,
            picture,
            style,
        };
        if !bubble.paint(anchor, w, cx) {
            // 内存不足或图集空间不够时仍显示数值，不能沿用上一个参数的样张。
            self.release(w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thumb_and_pointer_use_the_same_track_even_for_custom_ranges() {
        for (min, max) in [(1, 64), (12, 72), (1, 1024), (37, 37)] {
            for value in min..=max {
                let r = ToolSizeConfig::new(min, max, value);
                let track = Track::new(
                    Bounds::new(point(px(132.5), px(257.)), size(px(295.5), px(20.))),
                    r,
                );
                assert_eq!(track.value(track.thumb.x, r), value);
                assert!(track.hit(track.thumb));
                assert!(!track.hit(track.thumb + point(px(8.), px(0.))));
                assert_eq!(track.value(px(-1.), r), min);
                assert_eq!(track.value(px(999.), r), max);
            }
        }
    }

    #[test]
    fn hover_is_rearmed_only_after_leaving_the_thumb() {
        assert_eq!(Mode::Hidden.pointer(true), Mode::Waiting);
        assert_eq!(Mode::Waiting.pointer(false), Mode::Hidden);
        assert_eq!(Mode::Hover.pointer(false), Mode::Hidden);
        assert_eq!(Mode::Released.pointer(true), Mode::Released);
        assert_eq!(Mode::Released.pointer(false).pointer(true), Mode::Waiting);
        for mode in [
            Mode::Brief(Adjustment::Stepper),
            Mode::Brief(Adjustment::Range),
            Mode::Brief(Adjustment::Keyboard),
            Mode::Drag,
        ] {
            assert_eq!(mode.pointer(false), mode);
            assert_eq!(mode.pointer(true), mode);
        }
    }
}
