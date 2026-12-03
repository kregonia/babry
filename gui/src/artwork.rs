//! 紧凑的工具样张。颜色来自工作台色板，不截屏、不加载位图，也不运行定时器。
use crate::design::{Theme, strong};
use gpui::{Bounds, Div, PathBuilder, Window, canvas, div, fill, point, prelude::*, px, rgb, size};

pub fn tool_sample(key: &'static str, value: u32, t: Theme) -> Div {
    let drawing = canvas(
        |_, _, _| (),
        move |b, _, w, _| {
            let c = b.center();
            let p = |x, y| c + point(px(x), px(y));
            let rect = |x, y, a, h| Bounds::new(p(x, y), size(px(a), px(h)));
            let paint = |w: &mut Window, a: PathBuilder| {
                if let Ok(path) = a.build() {
                    w.paint_path(path, rgb(t.accent));
                }
            };
            // 只是样张；较大笔宽在有限的样张高度内封顶，数值和实际导出不受影响。
            let width = (if key == "highlighter" {
                value.saturating_mul(3).clamp(6, 4096)
            } else {
                value
            })
            .min(12) as f32;
            match key {
                "pen" | "highlighter" | "eraser" => {
                    let mut a = PathBuilder::stroke(px(width));
                    let x = (f32::from(b.size.width) * 0.31).min(150.);
                    a.move_to(p(-x, 6.));
                    a.cubic_bezier_to(p(-x * 0.1, 0.), p(-x * 0.45, -14.), p(-x * 0.25, -11.));
                    a.cubic_bezier_to(p(x, -6.), p(x * 0.22, 15.), p(x * 0.60, 6.));
                    paint(w, a);
                    for (x, y) in [(-x, 6.), (x, -6.)] {
                        w.paint_quad(
                            fill(
                                rect(x - width / 2., y - width / 2., width, width),
                                rgb(t.accent),
                            )
                            .corner_radii(px(width / 2.)),
                        );
                    }
                    if key == "eraser" {
                        w.paint_quad(fill(
                            rect(-6., -14., 12., 28.),
                            rgb(t.hue(0xecf3fc, 0x273342)),
                        ));
                    } else {
                        let ring = width + 8.;
                        w.paint_quad(
                            fill(
                                rect(x - ring / 2., -6. - ring / 2., ring, ring),
                                gpui::transparent_black(),
                            )
                            .corner_radii(px(ring / 2.))
                            .border_widths(px(1.))
                            .border_color(rgb(t.muted)),
                        );
                    }
                }
                "square" | "rectangle" | "circle" => {
                    let a = if key == "rectangle" { 42. } else { 21. };
                    w.paint_quad(
                        fill(rect(-a / 2., -10.5, a, 21.), gpui::transparent_black())
                            .border_widths(px(width.min(6.)))
                            .border_color(rgb(t.accent))
                            .corner_radii(px(if key == "circle" { 10.5 } else { 1. })),
                    );
                }
                "line" | "arrow" => {
                    let mut a = PathBuilder::stroke(px(width));
                    a.move_to(p(-37., 5.));
                    a.line_to(p(36., -5.));
                    paint(w, a);
                    if key == "arrow" {
                        let mut a = PathBuilder::fill();
                        a.add_polygon(&[p(26., -9.), p(42., -5.), p(29., 2.)], true);
                        paint(w, a);
                    }
                }
                "mosaic" | "blur" | "blur_strength" => {
                    let cell = (value as f32 / 4. + 3.).clamp(3., 9.);
                    let colors = [t.accent, t.tint, t.muted];
                    for i in 0..8 {
                        for j in 0..2 {
                            w.paint_quad(
                                fill(
                                    rect(
                                        (i as f32 - 4.) * cell,
                                        (j as f32 - 1.) * cell,
                                        cell,
                                        cell,
                                    ),
                                    rgb(colors[(i + j) % 3]),
                                )
                                .corner_radii(px(if key == "mosaic" { 0. } else { cell / 3. })),
                            );
                        }
                    }
                }
                _ => (),
            }
        },
    )
    .absolute()
    .inset_0();
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .h(px(38.))
        .rounded(px(7.))
        .bg(rgb(t.hue(0xecf3fc, 0x273342)))
        .child(drawing)
        .when(matches!(key, "number" | "text"), |d| {
            d.child(strong(
                if key == "number" { "①" } else { "Aa 文字" },
                (value as f32).clamp(9., 19.),
                t.accent,
            ))
        })
}
