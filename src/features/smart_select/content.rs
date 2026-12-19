//! 从缩略网格提取多行内容和卡片内的矩形，在原图验证表格。不依赖 OCR 或应用进程。
use super::{Candidate, Grid, RectPx, ShmImage, contains_rect};

#[derive(Clone, Copy, Debug)]
struct Span {
    left: usize,
    right: usize,
    top: usize,
    bottom: usize,
}

impl Span {
    fn height(self) -> usize {
        self.bottom - self.top
    }
    fn width(self) -> usize {
        self.right - self.left
    }
    fn extend(&mut self, other: Self) {
        self.left = self.left.min(other.left);
        self.right = self.right.max(other.right);
        self.bottom = self.bottom.max(other.bottom);
    }
    fn overlaps(self, other: Self) -> bool {
        self.left < other.right && self.right > other.left
    }
}

impl Grid<'_> {
    /// 一张渐变图或照片自身未必有平坦区域，卡片背景却常围出稳定的矩形。
    /// 按行寻找左右留白相同的缺口，并要求缺口上、下都有背景。
    pub(super) fn enclosed_content(
        &self,
        outer: [usize; 4],
        member: impl Fn(usize, usize) -> bool,
        holes: &mut Vec<RectPx>,
    ) {
        let [x, y, r, b] = outer;

        let mut hole: Option<Span> = None;
        let mut finish = |s: Span| {
            if s.height() < 14 || s.top <= y + 1 || s.bottom >= b {
                return;
            }
            let cap = |row| {
                (s.left..s.right).filter(|&col| member(col, row)).count() * 4 >= s.width() * 3
            };
            if !cap(s.top - 1) || !cap(s.bottom) {
                return;
            }
            holes.push(self.region(s.left, s.top, s.right, s.bottom));
        };
        for row in y + 1..b {
            let gap = (x + 2..r - 1).find(|&i| !member(i, row)).and_then(|left| {
                if left <= x + 2 || left - x > (r - x) / 4 {
                    return None;
                }
                let right = (left + 1..r).find(|&i| member(i, row))?;
                if right - left < 32 || right - left < (r - x) / 2 || right + 2 > r {
                    return None;
                }
                Some(Span {
                    left,
                    right,
                    top: row,
                    bottom: row + 1,
                })
            });
            if let (Some(prev), Some(next)) = (hole.as_mut(), gap)
                && prev.left.abs_diff(next.left) <= 3
                && prev.right.abs_diff(next.right) <= 3
            {
                prev.extend(next);
                continue;
            }
            if let Some(prev) = hole {
                finish(prev);
            }
            hole = gap;
        }
        if let Some(prev) = hole {
            finish(prev);
        }
    }

    /// 同一行的字形通常产生多次短距离亮度变化。长直线和大面积纹理不参与分组。
    fn text_lines(&self) -> Vec<Span> {
        let threshold = self.threshold.clamp(28, 76);
        let mut lines: Vec<Span> = Vec::new();
        let mut active: Vec<Span> = Vec::new();
        let mut strokes = Vec::with_capacity(self.aw);
        for y in 1..self.ah - 1 {
            strokes.clear();
            let row = &self.gx[y * self.aw..(y + 1) * self.aw];
            for (x, &v) in row.iter().enumerate() {
                if v >= threshold {
                    strokes.push(x);
                }
            }
            if strokes.len() < 3 {
                continue;
            }
            // 一个窗口可含并排的多列文字，不能对整行直接取外接矩形。
            active.retain(|line| {
                if line.bottom + 1 >= y {
                    return true;
                }
                lines.push(*line);
                false
            });
            for run in strokes.chunk_by(|a, b| *b - *a <= 16) {
                if run.len() < 3 {
                    continue;
                }
                let part = Span {
                    left: run[0],
                    right: run[run.len() - 1] + 1,
                    top: y,
                    bottom: y + 1,
                };
                let mut merged = part;
                for i in (0..active.len()).rev() {
                    if active[i].overlaps(part) {
                        let prev = active.swap_remove(i);
                        merged.top = merged.top.min(prev.top);
                        merged.extend(prev);
                    }
                }
                active.push(merged);
            }
        }
        lines.extend(active);
        lines.retain(|l| (2..=36).contains(&l.height()) && l.width() >= 3);
        lines.sort_unstable_by_key(|l| l.top);
        lines
    }

    pub(super) fn add_text_blocks(&self, items: &mut Vec<Candidate>, holes: &[RectPx]) {
        if self.aw < 96 || self.ah < 48 {
            return;
        }
        let lines = self.text_lines();
        let mut blocks: Vec<(Span, Span, usize)> = Vec::new();
        for line in lines {
            // 按相邻文字行的高度估算行距。空行分段，允许下一行缩进。
            let previous = blocks.iter_mut().rev().take(16).find(|(block, last, n)| {
                let h = last.height().max(line.height());
                line.top >= last.bottom
                    && line.top - last.bottom <= (h * 5 / 4).max(3)
                    && (*n < 2
                        || (line.top - last.top) * 2 * (*n - 1) <= (last.top - block.top) * 3)
                    && (block.overlaps(line) || block.left.abs_diff(line.left) <= h * 3)
            });
            if let Some((block, last, n)) = previous {
                block.extend(line);
                *last = line;
                *n += 1;
            } else {
                blocks.push((line, line, 1));
            }
        }
        for (block, _, n) in blocks {
            if n < 3 || block.width() < 36 || block.height() / n < 4 {
                continue;
            }
            let pad = (block.height() / n / 3).clamp(2, 8);
            let rect = self.region(
                block.left.saturating_sub(pad),
                block.top.saturating_sub(pad),
                (block.right + pad).min(self.aw),
                (block.bottom + pad).min(self.ah),
            );
            // 图像纹理有时会构成数行短笔画。已知插图或代码底色覆盖大部分
            // 笔画时保留完整矩形，避免把纹理或少量缩进文字误当独立段落。
            if holes.iter().any(|&hole| {
                let overlap = rect.clamp_to(hole);
                overlap.width * 10 >= rect.width * 9 && overlap.height * 10 >= rect.height * 9
            }) {
                continue;
            }
            // 紧贴文字的卡片和输入框优先保留完整外形。
            if items.iter().any(|c| {
                c.quality >= 0.78
                    && contains_rect(c.rect, rect)
                    && c.rect.height * 10 <= rect.height * 16
                    && c.rect.width <= rect.width * 2
            }) {
                continue;
            }
            items.push(Candidate {
                rect,
                quality: 0.83,
                seed: false,
                primary: false,
                layer: 0,
            });
        }
    }
}

struct Table {
    rect: RectPx,
    xs: Vec<i32>,
    ys: Vec<i32>,
}

// 缩略图可能跳过 1px 的格线。从候选边缘回原图寻找连续、同色、交叉的格线。
fn table_at(image: &ShmImage, x: i32, y: i32) -> Option<Table> {
    let bounds = RectPx::new(0, 0, image.width(), image.height());
    if y <= bounds.y || y + 1 >= bounds.bottom() {
        return None;
    }
    let pixel = |x: i32, y: i32| image.rgba(x as u32, y as u32);
    let color = pixel(x, y);
    let matches = |x, y| pixel(x, y) == color;
    if matches(x, y - 2) || matches(x, y + 2) {
        return None;
    }
    let (mut l, mut r) = (x, x);
    while l > bounds.x && matches(l - 1, y) {
        l -= 1;
    }
    while r + 1 < bounds.right() && matches(r + 1, y) {
        r += 1;
    }
    if r - l < 72 {
        return None;
    }
    let sides = |v| matches(l, v) && matches(r, v);
    let (mut t, mut b) = (y, y);
    while t > bounds.y && sides(t - 1) {
        t -= 1;
    }
    while b + 1 < bounds.bottom() && sides(b + 1) {
        b += 1;
    }
    if b - t < 40 {
        return None;
    }
    // 忽略多像素格线的重复边。要求至少两行两列，避免把普通面板当成表格。
    let lines = |start: i32, end: i32, vertical: bool| {
        let (a, z) = if vertical { (t, b) } else { (l, r) };
        let mut lines = Vec::new();
        for pos in start..=end {
            if lines.last().is_some_and(|last| pos - last < 10) {
                continue;
            }
            let is_line = |p, v| {
                if vertical {
                    matches(p, v)
                } else {
                    matches(v, p)
                }
            };
            let mut thin = 0;
            if (0..=12).all(|i| {
                let v = a + (z - a) * i / 12;
                if !is_line(pos, v) {
                    return false;
                }
                if !is_line(pos - 2, v) && !is_line(pos + 2, v) {
                    thin += 1;
                }
                true
            }) && thin >= 7
            {
                lines.push(pos);
            }
            if lines.len() > 32 {
                return None;
            }
        }
        (lines.len() >= 3 && end - lines.last()? < 10).then_some(lines)
    };
    let xs = lines(l, r, true)?;
    let ys = lines(t, b, false)?;
    if xs.len() * ys.len() > 160 {
        return None;
    }
    Some(Table {
        rect: RectPx::new(l, t, (r - l + 1) as u32, (b - t + 1) as u32),
        xs,
        ys,
    })
}

pub(super) fn add_tables(image: &ShmImage, items: &mut Vec<Candidate>) {
    let mut tables: Vec<(usize, Table)> = Vec::new();
    for c in items
        .iter()
        .filter(|c| !c.seed && c.quality >= 0.80 && c.rect.width >= 32 && c.rect.height >= 16)
        .take(48)
    {
        let r = c.rect;
        if tables
            .iter()
            .any(|(z, t)| *z == c.layer && contains_rect(t.rect, r))
        {
            continue;
        }
        let x = r.x + r.width as i32 / 2;
        if let Some(table) = [r.y, r.y - 1, r.bottom(), r.bottom() - 1]
            .into_iter()
            .find_map(|y| table_at(image, x, y))
            && contains_rect(table.rect, r)
            && !tables.iter().any(|(_, t)| t.rect == table.rect)
        {
            // 整屏网格也能发现浮窗里的格线，需要继承实际窗口层级。
            let layer = items
                .iter()
                .filter(|s| s.seed && contains_rect(s.rect, table.rect))
                .map(|s| s.layer)
                .max()
                .unwrap_or(c.layer);
            tables.push((layer, table));
        }
        if tables.len() >= 4 {
            break;
        }
    }
    for (layer, t) in tables {
        // 去掉跨过格线的伪单元格，保留各格内的按钮、图标。
        items.retain(|c| {
            let r = c.rect;
            c.seed
                || c.layer != layer
                || !contains_rect(t.rect, r)
                || !(t.xs.iter().any(|x| *x > r.x + 2 && *x < r.right() - 2)
                    || t.ys.iter().any(|y| *y > r.y + 2 && *y < r.bottom() - 2))
        });
        let mut push = |rect| {
            items.push(Candidate {
                rect,
                quality: 0.96,
                seed: false,
                primary: false,
                layer,
            })
        };
        push(t.rect);
        for y in t.ys.windows(2) {
            let height = (y[1] - y[0] + 1) as u32;
            push(RectPx::new(t.rect.x, y[0], t.rect.width, height));
            for x in t.xs.windows(2) {
                push(RectPx::new(x[0], y[0], (x[1] - x[0] + 1) as u32, height));
            }
        }
    }
}
