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
                    a.move_to(p(-46., 3.));
                    a.cubic_bezier_to(p(-4., 0.), p(-25., -8.), p(-18., -7.));
                    a.cubic_bezier_to(p(46., -3.), p(12., 8.), p(26., 6.));
                    paint(w, a);
                    for (x, y) in [(-46., 3.), (46., -3.)] {
                        w.paint_quad(
                            fill(
                                rect(x - width / 2., y - width / 2., width, width),
                                rgb(t.accent),
                            )
                            .corner_radii(px(width / 2.)),
                        );
                    }
                    if key == "eraser" {
                        w.paint_quad(fill(rect(-6., -11., 12., 22.), rgb(t.paper)));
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
        .h(px(29.))
        .rounded(px(5.))
        .bg(rgb(t.paper))
        .child(drawing)
        .when(matches!(key, "number" | "text"), |d| {
            d.child(strong(
                if key == "number" { "①" } else { "Aa 文字" },
                (value as f32).clamp(9., 19.),
                t.accent,
            ))
        })
}
