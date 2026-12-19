//! OCR 阅读顺序与断行。保留原文，排版产生的换行不写回剪贴板。
use crate::ocr::{OcrBlock, OcrResult};

pub(crate) struct Reading {
    pub text: String,
    pub original: Option<String>,
}

fn cjk(c: char) -> bool {
    matches!(c, '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' |
        '\u{ac00}'..='\u{d7af}' | '\u{f900}'..='\u{faff}' | '\u{ff01}'..='\u{ff60}' |
        '\u{20000}'..='\u{323af}')
}

fn append(out: &mut String, part: &str) {
    if let (Some(a), Some(b)) = (out.chars().next_back(), part.chars().next())
        && !a.is_whitespace()
        && !b.is_whitespace()
        && !cjk(a)
        && !cjk(b)
        && !"([{/’-'".contains(a)
        && !".,;:!?%)]}/’-'".contains(b)
    {
        out.push(' ');
    }
    out.push_str(part);
}

fn continuation(left: &str, right: &str) -> bool {
    let (Some(a), Some(b)) = (left.chars().next_back(), right.chars().next()) else {
        return false;
    };
    if a.is_whitespace()
        || b.is_whitespace()
        || "。！？；：.!?;:|{}」”".contains(a)
        || "-*#•●▪>|\u{60}【".contains(b)
        || (b.is_ascii_digit()
            && right
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .starts_with(['.', '、', ')', '）']))
        || left.contains('\t')
        || right.contains('\t')
    {
        return false;
    }
    cjk(a) || cjk(b) || b.is_lowercase()
}

fn join_lines(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev = None;
    for line in raw.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(left) = prev {
            if continuation(left, line) {
                append(&mut out, line);
            } else {
                out.push('\n');
                out.push_str(line);
            }
        } else {
            out.push_str(line);
        }
        prev = Some(line);
    }
    out
}

fn from_blocks(blocks: &mut [OcrBlock]) -> String {
    // 按行中心聚类，再按行内横坐标排序，避免固定像素分桶切开略有倾斜的一行。
    let center = |b: &OcrBlock| i64::from(b.rect.y) * 2 + i64::from(b.rect.height);
    blocks.sort_by_key(|b| (center(b), b.rect.x));
    let mut out = String::new();
    let mut previous: Option<(i64, i64, i64, i64)> = None;
    let mut last_line = String::new();
    let mut rest = blocks;
    while let Some(first) = rest.first() {
        let y = center(first);
        let h = i64::from(first.rect.height);
        let count = rest.partition_point(|b| center(b) - y <= h);
        let (row, tail) = rest.split_at_mut(count);
        rest = tail;
        row.sort_by_key(|b| b.rect.x);
        let x = i64::from(row[0].rect.x);
        let mut end = x;
        let mut line = String::new();
        for b in row {
            let start = i64::from(b.rect.x);
            if !line.is_empty() && start - end > 2 * h {
                line.push('\t');
            }
            append(&mut line, b.text.trim());
            end = start + i64::from(b.rect.width);
        }
        if let Some((px, py, ph, width)) = previous {
            let close = y - py <= 2 * (ph + h) && (px - x).abs() <= h.max(ph);
            if close && width * 2 >= end - x && continuation(&last_line, &line) {
                append(&mut out, &line);
            } else {
                out.push('\n');
                out.push_str(&line);
            }
        } else {
            out.push_str(&line);
        }
        previous = Some((x, y, h, end - x));
        last_line = line;
    }
    out
}

impl From<OcrResult> for Reading {
    fn from(mut result: OcrResult) -> Self {
        let mut original = result.text;
        result.blocks.retain(|b| !b.text.trim().is_empty());
        if original.trim().is_empty() {
            original = result
                .blocks
                .iter()
                .map(|b| b.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
        }
        // Mobile/仅 blocks 的协议会逐块插入换行。已有独立全文时优先保留引擎的字符和空格。
        let fragmented = !result.blocks.is_empty()
            && original
                .lines()
                .map(str::trim)
                .eq(result.blocks.iter().map(|b| b.text.trim()));
        let text = if fragmented {
            from_blocks(&mut result.blocks)
        } else {
            join_lines(&original)
        };
        Self {
            original: (text != original).then_some(original),
            text,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::RectPx;

    fn block(text: &str, x: i32, y: i32, width: u32) -> OcrBlock {
        OcrBlock {
            text: text.into(),
            rect: RectPx::new(x, y, width, 20),
            confidence: None,
        }
    }
    #[test]
    fn fragmented_rows_and_paragraphs() {
        let r = Reading::from(OcrResult {
            text: String::new(),
            blocks: vec![
                block("是一句", 64, 8, 60),
                block("这仍然", 0, 11, 60),
                block("完整的话。", 1, 36, 100),
                block("Hello", 0, 90, 40),
                block("world", 47, 89, 45),
                block("!", 92, 90, 8),
            ],
        });
        assert_eq!(r.text, "这仍然是一句完整的话。\nHello world!");
        assert!(r.original.unwrap().starts_with("是一句\n这仍然"));
    }

    #[test]
    fn respects_full_text_and_empty_lines() {
        let text = "原文还有\n漏检的字。\n\nA wrapped\nsentence.\n  code\n- list";
        let r = Reading::from(OcrResult {
            text: text.into(),
            blocks: vec![block("原文", 0, 0, 40)],
        });
        assert_eq!(
            r.text,
            "原文还有漏检的字。\n\nA wrapped sentence.\n  code\n- list"
        );
        assert_eq!(r.original.as_deref(), Some(text));
    }
}
