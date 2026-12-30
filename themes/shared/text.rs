//! 两个官方 HUD 共用的字形回调与单行文字绘制。坐标与字号均为逻辑像素。
use super::{ColorValue, Painter, paint};
use babry_hud_protocol::{
    HUD_VERB_CLOSE, HUD_VERB_CUBIC_TO, HUD_VERB_LINE_TO, HUD_VERB_MOVE_TO, HUD_VERB_QUAD_TO,
    HudFontApiC, HudPathVerbC, HudRectF, HudStrC,
};
use core::ffi::c_void;
use tiny_skia::{FillRule, Path, PathBuilder};

pub(super) struct LabelStyle {
    pub size: f32,
    pub padding: f32,
    pub min_width: f32,
}

impl LabelStyle {
    fn measure(&self, api: &HudFontApiC, text: &str) -> f32 {
        (api.measure)(api.ctx, HudStrC::from_str(text), self.size, 420.0).width
    }

    // 长截图进度仍按原来的整行宽度和最小宽度布局。
    pub fn progress_width(&self, fonts: Option<&HudFontApiC>, text: &str) -> f32 {
        let width = fonts.map_or(0.0, |api| self.measure(api, text));
        (width + self.padding).max(self.min_width)
    }

    pub fn selection_width(&self, fonts: Option<&HudFontApiC>, text: &str) -> f32 {
        let Some(api) = fonts else {
            return self.min_width;
        };
        // 每位预留当前字体最宽的数字，避免拖动时因比例数字反复伸缩、重建缓冲区。
        // 分隔符、窗口或区域名称等仍按原文测量。
        let digit_width = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"]
            .into_iter()
            .map(|d| self.measure(api, d))
            .fold(0.0, f32::max);
        let digits = text.bytes().filter(u8::is_ascii_digit).count();
        let rest = text
            .split(|c: char| c.is_ascii_digit())
            .filter(|s| !s.is_empty())
            .map(|s| self.measure(api, s))
            .sum::<f32>();
        digits as f32 * digit_width + rest + self.padding
    }
}

struct GlyphCtx<'a> {
    emit: &'a mut dyn FnMut(Path),
}

// 普通文字可直接绘制每个字形，居中的提示要先收齐整行路径。两者共用相同的解析逻辑。
pub(super) fn for_each_glyph(
    fonts: Option<&HudFontApiC>,
    s: &str,
    x: f32,
    y: f32,
    size: f32,
    wrap: f32,
    mut emit: impl FnMut(Path),
) {
    let Some(api) = fonts else { return };
    if s.is_empty() {
        return;
    }
    let mut ctx = GlyphCtx { emit: &mut emit };
    (api.outline)(
        api.ctx,
        HudStrC::from_str(s),
        x,
        y,
        size,
        wrap,
        glyph_sink,
        core::ptr::from_mut(&mut ctx).cast(),
    );
}

extern "C" fn glyph_sink(user_data: *mut c_void, verbs: *const HudPathVerbC, len: usize) {
    if user_data.is_null() || verbs.is_null() || len == 0 {
        return;
    }
    // outline 同步调用此函数，栈上的 GlyphCtx 在回调期间有效。
    // 宿主会为下一个字形复用 verbs 缓冲区，因此要在返回前构造独立的 Path。
    let ctx = unsafe { &mut *user_data.cast::<GlyphCtx<'_>>() };
    let list = unsafe { core::slice::from_raw_parts(verbs, len) };
    let mut b = PathBuilder::new();
    for v in list {
        let p = v.points;
        match v.verb {
            HUD_VERB_MOVE_TO => b.move_to(p[0], p[1]),
            HUD_VERB_LINE_TO => b.line_to(p[0], p[1]),
            HUD_VERB_QUAD_TO => b.quad_to(p[0], p[1], p[2], p[3]),
            HUD_VERB_CUBIC_TO => b.cubic_to(p[0], p[1], p[2], p[3], p[4], p[5]),
            HUD_VERB_CLOSE => b.close(),
            _ => {}
        }
    }
    if let Some(path) = b.finish() {
        (ctx.emit)(path);
    }
}

impl Painter<'_> {
    /// 整行只排版一次。未指定左边距时水平居中，悬停提示保留原有的文字起点。
    pub(super) fn label_text(
        &mut self,
        fonts: Option<&HudFontApiC>,
        text: &str,
        b: HudRectF,
        size: f32,
        color: ColorValue,
        left_inset: Option<f32>,
    ) {
        if color[3] == 0 {
            return;
        }
        let x = left_inset.map_or(0.0, |inset| b.x + inset);
        let mut glyphs = Vec::new();
        let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
        let (mut top, mut bottom) = (f32::INFINITY, f32::NEG_INFINITY);
        for_each_glyph(fonts, text, x, 0.0, size, f32::INFINITY, |path| {
            // 排版宽度包含字形两侧的空白，贝塞尔控制点也可能落在实际笔画之外。
            if let Some(bounds) = path.compute_tight_bounds()
                && bounds.width() > 0.0
                && bounds.height() > 0.0
            {
                left = left.min(bounds.left());
                right = right.max(bounds.right());
                top = top.min(bounds.top());
                bottom = bottom.max(bounds.bottom());
                glyphs.push(path);
            }
        });
        if glyphs.is_empty() {
            return;
        }
        let dx = if left_inset.is_some() {
            0.0
        } else {
            b.x + (b.width - left - right) * 0.5
        };
        let dy = b.y + b.height * 0.5 - (top + bottom) * 0.5;
        // 整行共用一次平移，保留混排字形的基线关系，之后再应用画布缩放。
        let transform = self.transform.pre_translate(dx, dy);
        let fill = paint(color);
        for path in &glyphs {
            self.pm
                .fill_path(path, &fill, FillRule::Winding, transform, None);
        }
    }
}
