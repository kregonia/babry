//! 两个官方主题共用的标签测试，使用固定轮廓，避免依赖系统字体。
use babry_hud_protocol::{
    BabryHudV1, HUD_VERB_CLOSE, HUD_VERB_CUBIC_TO, HUD_VERB_MOVE_TO, HUD_VERB_QUAD_TO, HudCanvasC,
    HudFontApiC, HudGlyphSinkFn, HudPathVerbC, HudRectF, HudSizeF, HudSizeU, HudStrC,
    HudTextMetricsC,
};
use core::{ffi::c_void, ptr};
use tiny_skia::Pixmap;

pub(super) fn with_test_fonts<T>(draw: impl FnOnce(&HudFontApiC) -> T) -> (T, u32) {
    extern "C" fn measure(_: *mut c_void, text: HudStrC, _: f32, _: f32) -> HudTextMetricsC {
        let width = unsafe { text.as_str() }
            .chars()
            .map(|ch| match ch {
                '1' => 3.0,
                '8' => 8.0,
                _ => 5.0,
            })
            .sum();
        HudTextMetricsC {
            width,
            ..HudTextMetricsC::default()
        }
    }

    extern "C" fn outline(
        ctx: *mut c_void,
        text: HudStrC,
        x: f32,
        y: f32,
        _: f32,
        _: f32,
        sink: HudGlyphSinkFn,
        data: *mut c_void,
    ) -> HudSizeF {
        // ctx 指向 with_test_fonts 在同步绘制期间持有的计数器。
        unsafe { *ctx.cast::<u32>() += 1 };
        let verb = |verb, points| HudPathVerbC {
            verb,
            points,
            _pad: [0; 3],
        };
        for (i, ch) in unsafe { text.as_str() }.chars().enumerate() {
            let x = x + 12.0 * i as f32;
            // 两个字形的实际纵向范围分别为 4..10 和 8..14，控制点在轮廓之外。
            let (start, curve) = match ch {
                '形' => (
                    y + 10.0,
                    verb(
                        HUD_VERB_QUAD_TO,
                        [x + 4.0, y - 2.0, x + 8.0, y + 10.0, 0.0, 0.0],
                    ),
                ),
                'g' => (
                    y + 8.0,
                    verb(
                        HUD_VERB_CUBIC_TO,
                        [x, y + 16.0, x + 8.0, y + 16.0, x + 8.0, y + 8.0],
                    ),
                ),
                _ => continue,
            };
            let path = [
                verb(HUD_VERB_MOVE_TO, [x, start, 0.0, 0.0, 0.0, 0.0]),
                curve,
                verb(HUD_VERB_CLOSE, [0.0; 6]),
            ];
            sink(data, path.as_ptr(), path.len());
        }
        HudSizeF::default()
    }

    let mut calls = 0u32;
    let fonts = HudFontApiC {
        ctx: core::ptr::from_mut(&mut calls).cast(),
        measure,
        outline,
    };
    (draw(&fonts), calls)
}

pub(super) fn check_layout(hud: &BabryHudV1, progress: HudRectF, padding: f32) {
    let selection = HudRectF {
        x: 40.0,
        y: 80.0,
        ..HudRectF::default()
    };
    let screen = HudSizeU {
        width: 800,
        height: 600,
    };
    with_test_fonts(|fonts| {
        let width = |s| {
            (hud.selection_label_box)(ptr::null(), selection, HudStrC::from_str(s), fonts, screen)
                .width
        };
        // 每个数字占 8，每个非数字占 5。跨位数时才改变宽度。
        assert_eq!(width("11 × 11"), 4.0 * 8.0 + 3.0 * 5.0 + padding);
        assert_eq!(width("88 × 88"), width("11 × 11"));
        assert_eq!(width("100 × 88"), width("88 × 88") + 8.0);
        assert_eq!(
            width("11 × 11  ·  窗口  1/2"),
            width("11 × 11") + 10.0 * 5.0 + 2.0 * 8.0
        );
        let status = |s| (hud.label_box)(selection, HudStrC::from_str(s), fonts, 1.0);
        assert_eq!(status("准备中"), progress);
        // 超过最小宽度时，进度文字仍按实际数字宽度计算。
        assert_eq!(
            status("已拼接 11118888 px，请继续滚动").width,
            13.0 * 5.0 + 4.0 * (3.0 + 8.0) + padding
        );
    });
}

pub(super) fn ink_margins(
    b: HudRectF,
    scale: f32,
    draw: impl Fn(&mut HudCanvasC, *const HudFontApiC) -> bool,
) -> [u32; 4] {
    let render = |fonts: *const HudFontApiC| {
        let mut image = Pixmap::new(
            (b.width * scale).ceil() as u32,
            (b.height * scale).ceil() as u32,
        )
        .unwrap();
        let mut canvas = HudCanvasC {
            len: image.data().len(),
            width: image.width(),
            height: image.height(),
            data: image.data_mut().as_mut_ptr(),
            sx: scale,
            sy: scale,
            kx: 0.0,
            ky: 0.0,
            tx: -b.x * scale,
            ty: -b.y * scale,
        };
        assert!(draw(&mut canvas, fonts));
        image
    };
    let blank = render(ptr::null());
    let (image, calls) = with_test_fonts(|fonts| render(fonts));
    assert_eq!(calls, 1);
    // 和空白背景相减，测量两条曲线整体的笔画范围，排除边框、渐变和吸附色条。
    let (w, h) = (image.width(), image.height());
    let (mut left, mut right, mut top, mut bottom) = (w, w, h, h);
    for y in 0..h {
        for x in 0..w {
            if image.pixel(x, y) != blank.pixel(x, y) {
                left = left.min(x);
                right = right.min(w - 1 - x);
                top = top.min(y);
                bottom = bottom.min(h - 1 - y);
            }
        }
    }
    assert!(left < w && top < h, "未绘制字形");
    [left, right, top, bottom]
}

pub(super) fn check_centering(hud: &BabryHudV1) {
    let b = HudRectF {
        x: 40.0,
        y: 80.0,
        width: 56.0,
        height: 24.0,
    };
    for scale in [1.0, 1.25, 1.5, 2.0] {
        for snapped in [false, true] {
            let [left, right, top, bottom] = ink_margins(b, scale, |canvas, fonts| {
                (hud.draw_label)(
                    canvas,
                    b,
                    HudStrC::from_str("形g"),
                    fonts,
                    ptr::null(),
                    true,
                    snapped,
                )
            });
            let (w, h) = (b.width * scale, b.height * scale);
            // 两个字形合计宽 20、高 10。抗锯齿可能使两个端点各多覆盖一个像素。
            assert!((w - (left + right) as f32 - scale * 20.0).abs() <= 2.0);
            assert!((h - (top + bottom) as f32 - scale * 10.0).abs() <= 2.0);
            assert!(left.abs_diff(right) <= 1, "{left} / {right}");
            assert!(top.abs_diff(bottom) <= 1, "{top} / {bottom}");
        }
    }
}
