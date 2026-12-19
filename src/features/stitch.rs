//! 长截图拼接：比较相邻两帧的行特征，求出内容向上滚动的像素数并追加新行。
//!
//! 每帧先找出与上一帧基本相同的顶部/底部行（吸顶标题栏、底部工具栏），只在中间的
//! 滚动区域里匹配位移。行特征是把一行分成最多 64 段后的平均灰度，允许字体渲染或
//! 光标闪烁带来的轻微差异。按条带保存 RGB 行，转换到共享画布时逐带释放。

use crate::shm_image::ShmImage;

/// 单帧 RGB 像素，行紧密排列。
#[derive(Clone, Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Frame {
    pub fn row(&self, y: u32) -> &[u8] {
        let len = self.width as usize * 3;
        &self.rgb[y as usize * len..(y as usize + 1) * len]
    }
}

/// 一次 `push` 的结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Push {
    /// 第一帧，作为拼接起点。
    Started,
    /// 内容向上滚动了若干行，已追加。
    Appended(u32),
    /// 与上次已拼接的帧相比没有滚动（允许局部动画）。
    Unchanged,
    /// 回滚到已有内容，保留上次成功拼接的帧作为参照。
    Rewound,
    /// 找不到可靠的重叠，保留上次成功拼接的帧作为参照。
    Lost,
    /// 帧尺寸与第一帧不同，已丢弃。
    Mismatch,
    /// 已达到高度上限，不再追加。
    Full,
}

/// 拼接结果的高度上限；超过后忽略继续滚动，避免无限增长的内存占用。
pub const MAX_HEIGHT: u32 = 40_000;
const BINS: usize = 64;
/// 行内段间灰度差低于该值视为空白行，不参与匹配评分。
const DETAIL: u8 = 10;
/// 匹配行的平均每段灰度差上限。
const TOLERANCE: u32 = 3;
const MIN_ROWS: usize = 8;

#[derive(PartialEq)]
struct Profile {
    bins: Vec<[u8; BINS]>,
    detail: Vec<bool>,
    // 每行采样的平均色差 (R-G, B-G)，防止灰度近似、颜色不同的行被误认。
    chroma: Vec<[i16; 2]>,
}

impl Profile {
    fn similar_color(&self, y: usize, other: &Self, at: usize) -> bool {
        let a = self.chroma[y];
        let b = other.chroma[at];
        a[0].abs_diff(b[0]) <= 12 && a[1].abs_diff(b[1]) <= 12
    }
}

fn profile(frame: &Frame) -> Profile {
    let width = frame.width as usize;
    // 只在计算特征时略去两侧的细滚动条，原始像素仍完整保留。
    let margin = (width / 50).min(18).min(width.saturating_sub(BINS) / 2);
    let width = width - 2 * margin;
    let bins = BINS.min(width);
    let mut bin_spans = [(0usize, 0usize, 0usize, 1u32); BINS];
    for (bin, span) in bin_spans.iter_mut().enumerate().take(bins) {
        let (start, end) = (bin * width / bins, (bin + 1) * width / bins);
        let mid = (start + end) / 2 * 3;
        let count = (end - start).max(1) as u32;
        *span = (start * 3, end * 3, mid, count);
    }
    let mut rows = Vec::with_capacity(frame.height as usize);
    let mut detail = Vec::with_capacity(frame.height as usize);
    let mut chroma = Vec::with_capacity(frame.height as usize);
    for y in 0..frame.height {
        let row = &frame.row(y)[margin * 3..];
        let mut out = [0u8; BINS];
        let mut tint = [0i16; 2];
        for (value, &(start_b, end_b, mid_b, count)) in
            out.iter_mut().zip(bin_spans.iter()).take(bins)
        {
            let green = i16::from(row[mid_b + 1]);
            tint[0] += i16::from(row[mid_b]) - green;
            tint[1] += i16::from(row[mid_b + 2]) - green;
            let sum: u32 = row[start_b..end_b]
                .chunks_exact(3)
                .map(|p| (u32::from(p[0]) * 77 + u32::from(p[1]) * 150 + u32::from(p[2]) * 29) >> 8)
                .sum();
            *value = (sum / count) as u8;
        }
        let used = &out[..bins];
        let max = used.iter().max().copied().unwrap_or(0);
        let min = used.iter().min().copied().unwrap_or(0);
        rows.push(out);
        detail.push(max - min >= DETAIL);
        chroma.push(tint.map(|v| v / bins.max(1) as i16));
    }
    Profile {
        bins: rows,
        detail,
        chroma,
    }
}

fn row_cost(a: &[u8; BINS], b: &[u8; BINS]) -> u32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| u32::from(x.abs_diff(*y)))
        .sum()
}

/// 优先以变化跨越多列的行确定滚动范围，略过吸顶栏的局部动画。
/// 如果只有窄列在动，改用不同的文字行定位，不用全宽平均误差猜测位移。
fn scrolling_rows(
    prev: &Profile,
    cur: &Profile,
    bins: usize,
) -> Option<(std::ops::Range<usize>, bool)> {
    let h = prev.bins.len();
    let moving = |&y: &usize| {
        !prev.similar_color(y, cur, y)
            || prev.bins[y]
                .iter()
                .zip(&cur.bins[y])
                .filter(|(a, b)| a.abs_diff(**b) > TOLERANCE as u8)
                .nth(bins / 16)
                .is_some()
    };
    let top = (0..h).find(moving);
    let narrow = top.is_none();
    let changed = |&y: &usize| {
        // 细窄文字也能滚动，但竖直整段同色的指示器不应改变边界。
        let same =
            |other: usize| prev.bins[y] == prev.bins[other] && cur.bins[y] == cur.bins[other];
        prev.bins[y]
            .iter()
            .zip(&cur.bins[y])
            .any(|(a, b)| a.abs_diff(*b) > TOLERANCE as u8)
            && !(y > 0 && same(y - 1) || y + 1 < h && same(y + 1))
    };
    let top = top.or_else(|| (0..h).find(changed))?;
    let bottom = if narrow {
        (top..h).rfind(changed)?
    } else {
        (top..h).rfind(moving)?
    } + 1;
    let limit = h * 2 / 5;
    Some((top.min(limit)..bottom.max(h - limit), narrow))
}

#[inline]
fn pattern_hash(row: &[u8; BINS]) -> u64 {
    let base = row[0];
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &v in row {
        h ^= u64::from(v.wrapping_sub(base));
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// 用不同的、只出现一次的特征行给位移投票。重复列表的分隔线、
/// 留白和同色块不能投票，少数行的悬停效果不影响其余行的判断。
fn consensus(prev: &Profile, cur: &Profile, rows: std::ops::Range<usize>) -> Option<isize> {
    use std::collections::HashMap;
    // 相对亮度用于定位，实际亮度再参与整段复核。
    let pattern = |row: &[u8; BINS]| row.map(|v| v.wrapping_sub(row[0]));
    let mut anchors: HashMap<u64, Option<usize>> = HashMap::with_capacity(rows.len());
    for y in rows.clone() {
        if prev.detail[y] {
            anchors
                .entry(pattern_hash(&prev.bins[y]))
                .and_modify(|at| *at = None)
                .or_insert(Some(y));
        }
    }
    let n = rows.len();
    let mut votes = vec![0usize; 2 * n];
    for y in rows.clone() {
        if cur.detail[y]
            && let Some(slot) = anchors.get_mut(&pattern_hash(&cur.bins[y]))
            && let Some(at) = *slot
            && pattern(&prev.bins[at]) == pattern(&cur.bins[y])
            && prev.similar_color(at, cur, y)
        {
            *slot = None;
            votes[at + n - y] += 1;
        }
    }
    let mut best = 0;
    let mut second = 0;
    let mut index = 0;
    for (i, count) in votes.into_iter().enumerate() {
        if count > best {
            second = best;
            best = count;
            index = i;
        } else {
            second = second.max(count);
        }
    }
    // 有多个相似段落时，最可能的位移必须明显领先。
    if best < MIN_ROWS || best < second * 2 {
        return None;
    }
    let shift = index as isize - n as isize;
    // 大量唯一行都留在原位时不追加。局部变化不必通过追加新行的强校验。
    if shift == 0 {
        return Some(0);
    }
    let (a, b) = if shift > 0 { (prev, cur) } else { (cur, prev) };
    let d = shift.unsigned_abs();
    // 一行相同的时间戳或数字也能贡献多个像素行，仍需检查整个重叠区域。
    let mut detail = 0;
    let mut equal = 0;
    for y in rows.start..rows.end - d {
        if a.detail[y + d] || b.detail[y] {
            if y > rows.start && a.bins[y + d] == a.bins[y + d - 1] && b.bins[y] == b.bins[y - 1] {
                continue;
            }
            detail += 1;
            let left = &a.bins[y + d];
            let right = &b.bins[y];
            equal += usize::from(
                left[0].abs_diff(right[0]) <= TOLERANCE as u8
                    && pattern(left) == pattern(right)
                    && a.similar_color(y + d, b, y),
            );
        }
    }
    (equal * 2 >= detail).then_some(shift)
}

/// 比较一组位移对应的重叠行，分数为每行的平均误差（放大 1024 倍）。
/// 限制少量异常行的权重，避免一条阴影、悬浮提示就否决整帧。
fn match_score(
    prev: &Profile,
    cur: &Profile,
    rows: std::ops::Range<usize>,
    shift: usize,
    bins: usize,
) -> Option<u64> {
    let span = rows.len();
    let overlap = span - shift;
    // 快速滚动后即使只剩一小段重叠也尝试匹配，但要求更低的误差和不同的行特征。
    let short = overlap < (span / 8).max(24);
    let limit = (if short { 1 } else { TOLERANCE }) * bins as u32;
    let mut cost = 0u64;
    let mut n = 0u64;
    // 周期相同的文字行，少数列不同就能代表完全不同的内容。
    // 至少三分之二的有效行必须每一列都接近，不能只看全屏平均值。
    let mut strong = 0u64;
    let mut varied = !short;
    let mut first = None;
    for y in rows.start..rows.end - shift {
        if !prev.detail[y + shift] && !cur.detail[y] {
            continue;
        }
        let a = &prev.bins[y + shift];
        let b = &cur.bins[y];
        let error = if prev.similar_color(y + shift, cur, y) {
            row_cost(a, b)
        } else {
            12 * bins as u32
        };
        if error <= 2 * bins as u32 && a.iter().zip(b).all(|(x, y)| x.abs_diff(*y) <= 6) {
            strong += 1;
        }
        cost += u64::from(error.min(12 * bins as u32));
        n += 1;
        if cost > u64::from(limit) * overlap as u64 {
            return None;
        }
        if !varied && error <= limit {
            varied = row_cost(first.get_or_insert(b), b) > TOLERANCE * bins as u32;
        }
    }
    (varied && strong * 3 >= n * 2 && n >= MIN_ROWS as u64 && cost <= u64::from(limit) * n)
        .then(|| cost * 1024 / n)
}

/// 静止也参与竞争。闪动的光标或正在加载的图片不能单凭一次近似匹配
/// 就把 1 px 或一整段重复内容追加到长图。负向匹配只用于识别回滚。
fn find_shift(prev: &Profile, cur: &Profile, bins: usize) -> Result<(usize, usize), Push> {
    let Some((rows, narrow)) = scrolling_rows(prev, cur, bins) else {
        return Err(Push::Unchanged);
    };
    if let Some(shift) = consensus(prev, cur, rows.clone()) {
        return if shift > 0 {
            Ok((shift as usize, rows.end))
        } else if shift == 0 {
            Err(Push::Unchanged)
        } else {
            Err(Push::Rewound)
        };
    }
    if narrow {
        let diff = rows
            .clone()
            .filter(|&y| prev.bins[y] != cur.bins[y])
            .count();
        return Err(if diff * 4 > rows.len() {
            Push::Lost
        } else {
            Push::Unchanged
        });
    }
    let still = match_score(prev, cur, rows.clone(), 0, bins);
    if still == Some(0) {
        return Err(Push::Unchanged);
    }
    let min_overlap = (rows.len() / 20).max(MIN_ROWS * 2);
    let mut best = None;
    for shift in 1..=rows.len().saturating_sub(min_overlap) {
        if let Some(score) = match_score(prev, cur, rows.clone(), shift, bins)
            && best.is_none_or(|(value, _)| score < value)
        {
            best = Some((score, shift));
            if score == 0 {
                break;
            }
        }
    }
    if still.is_some_and(|base| best.is_none_or(|(score, _)| score * 4 >= base * 3)) {
        return Err(Push::Unchanged);
    }
    if !matches!(best, Some((0, _))) {
        for shift in 1..=rows.len().saturating_sub(min_overlap) {
            if let Some(score) = match_score(cur, prev, rows.clone(), shift, bins)
                && best.is_none_or(|(value, _)| score < value)
            {
                return Err(Push::Rewound);
            }
        }
    }
    best.map(|(_, shift)| (shift, rows.end)).ok_or(Push::Lost)
}

/// 避免单个 Vec 扩容翻倍，结束时也无需同时持有完整 RGB 和 BGRA。
const STRIP_ROWS: usize = 128;

#[derive(Default)]
struct Strips {
    blocks: Vec<memmap2::MmapMut>,
    count: u32,
}

impl Strips {
    /// 先预留到最后一行（含固定底栏），失败时仍可导出上一帧。
    /// 独立匿名映射在 drop 时直接归还系统，避免分配器缓存整张长图。
    fn reserve(&mut self, height: u32, stride: usize) -> std::io::Result<()> {
        while self.blocks.len() < (height as usize).div_ceil(STRIP_ROWS) {
            self.blocks
                .push(memmap2::MmapMut::map_anon(stride * STRIP_ROWS)?);
        }
        Ok(())
    }

    fn append(&mut self, row: &[u8]) {
        let index = self.count as usize;
        let offset = index % STRIP_ROWS * row.len();
        self.blocks[index / STRIP_ROWS][offset..offset + row.len()].copy_from_slice(row);
        self.count += 1;
    }
}

/// 预览只保留一幅缩略图，大小与长图总像素数无关。
pub struct Preview {
    pub width: u32,
    pub height: u32,
    pub thumb: tiny_skia::Pixmap,
}
impl Preview {
    fn sample(width: u32, height: u32, mut rgb: impl FnMut(u32, u32) -> [u8; 3]) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let scale = (288. / width as f32).min(768. / height as f32).min(1.);
        let w = ((width as f32 * scale).round() as u32).max(1);
        let h = ((height as f32 * scale).round() as u32).max(1);
        let mut thumb = tiny_skia::Pixmap::new(w, h)?;
        // 两端包含首末行，预览同步显示固定页尾。
        for (y, line) in thumb
            .data_mut()
            .chunks_exact_mut(w as usize * 4)
            .enumerate()
        {
            let row = y as u32 * (height - 1) / (h - 1).max(1);
            for (x, p) in line.chunks_exact_mut(4).enumerate() {
                let [r, g, b] = rgb(x as u32 * (width - 1) / (w - 1).max(1), row);
                p.copy_from_slice(&[r, g, b, 255]);
            }
        }
        Some(Self {
            width,
            height,
            thumb,
        })
    }
    pub fn from_image(image: &ShmImage) -> Option<Self> {
        Self::sample(image.width(), image.height(), |x, y| {
            let [r, g, b, _] = image.rgba(x, y);
            [r, g, b]
        })
    }
}

pub struct Stitcher {
    width: u32,
    frame_height: u32,
    /// 已拼接的 RGB 行。
    rows: Strips,
    limit: u32,
    /// 最近一次被接受的帧及其行特征。
    last: Option<(Frame, Profile)>,
    /// 停在断开处时复用匹配结论，避免每帧重复搜索全部位移。
    rejected: Option<(Profile, Push)>,
    /// `rows` 的末尾对应 `last` 中的这一行（不含）；其后的行在结束时补齐。
    tail: u32,
    full: bool,
}

impl Default for Stitcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Stitcher {
    pub fn new() -> Self {
        Self::with_limit(MAX_HEIGHT)
    }

    pub fn with_limit(limit: u32) -> Self {
        Self {
            limit: limit.clamp(1, MAX_HEIGHT),
            width: 0,
            frame_height: 0,
            rows: Strips::default(),
            last: None,
            rejected: None,
            tail: 0,
            full: false,
        }
    }

    /// 当前拼接图的高度（含最后一帧尚未追加的底部行）。
    pub fn height(&self) -> u32 {
        self.rows.count + self.frame_height.saturating_sub(self.tail)
    }

    pub fn preview(&self) -> Option<Preview> {
        let (last, _) = self.last.as_ref()?;
        let stride = self.width as usize * 3;
        Preview::sample(self.width, self.height(), |x, y| {
            let row = if y < self.rows.count {
                let i = y as usize;
                let offset = (i % STRIP_ROWS) * stride;
                &self.rows.blocks[i / STRIP_ROWS][offset..offset + stride]
            } else {
                last.row(self.tail + (y - self.rows.count))
            };
            let p = x as usize * 3;
            [row[p], row[p + 1], row[p + 2]]
        })
    }

    pub fn is_full(&self) -> bool {
        self.full
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn push(&mut self, frame: Frame) -> Push {
        let Some((last, last_profile)) = self.last.as_ref() else {
            if self
                .rows
                .reserve(frame.height.min(self.limit), frame.width as usize * 3)
                .is_err()
            {
                self.full = true;
                return Push::Full;
            }
            self.width = frame.width;
            self.frame_height = frame.height;
            self.tail = frame.height;
            self.full = frame.height >= self.limit;
            for y in 0..frame.height.min(self.limit) {
                self.rows.append(frame.row(y));
            }
            let profile = profile(&frame);
            self.last = Some((frame, profile));
            return Push::Started;
        };
        if frame.width != self.width || frame.height != self.frame_height {
            return Push::Mismatch;
        }
        if self.full {
            return Push::Full;
        }
        if last.rgb == frame.rgb {
            return Push::Unchanged;
        }
        let cur = profile(&frame);
        if let Some((rejected, reason)) = &self.rejected
            && *rejected == cur
        {
            return *reason;
        }
        let bins = BINS.min(frame.width as usize);
        let (shift, bottom) = match find_shift(last_profile, &cur, bins) {
            Ok(position) => position,
            Err(reason) => {
                self.rejected = Some((cur, reason));
                return reason;
            }
        };
        self.rejected = None;
        // 预留固定底栏，最后一次滚动只保留放得下的内容。
        let room = self.limit.saturating_sub(self.height());
        let added = (shift as u32).min(room);
        if self
            .rows
            .reserve(self.height() + added, self.width as usize * 3)
            .is_err()
        {
            self.full = true;
            return Push::Full;
        }
        // 先让已拼接内容恰好结束在上一帧的滚动区域底部，再追加当前帧新露出的行。
        let bottom = bottom as u32;
        if self.tail > bottom {
            self.rows.count -= self.tail - bottom;
        } else {
            for y in self.tail..bottom {
                self.rows.append(last.row(y));
            }
        }
        for y in bottom - shift as u32..bottom - shift as u32 + added {
            self.rows.append(frame.row(y));
        }
        self.full = added == room;
        // 未能追加的滚动内容必须丢弃，finish 只补固定底栏。
        self.tail = bottom;
        self.last = Some((frame, cur));
        if added == 0 {
            Push::Full
        } else {
            Push::Appended(added)
        }
    }

    fn finish_strips(mut self) -> Option<(u32, Strips)> {
        let (last, _) = self.last.take()?;
        for y in self.tail..last.height {
            self.rows.append(last.row(y));
        }
        Some((self.width, self.rows))
    }

    /// 需要紧密 RGB 数据的调用方仍可使用原接口。
    pub fn finish(self) -> Option<(u32, u32, Vec<u8>)> {
        let (width, rows) = self.finish_strips()?;
        let size = width as usize * rows.count as usize * 3;
        let mut rgb = Vec::with_capacity(size);
        for block in rows.blocks {
            rgb.extend_from_slice(&block[..block.len().min(size - rgb.len())]);
        }
        Some((width, rows.count, rgb))
    }

    /// 画布内存按需分配物理页。消费一个条带便释放一个条带。
    pub fn finish_image(self) -> Result<ShmImage, String> {
        let (width, rows) = self.finish_strips().ok_or("长截图没有取到任何画面")?;
        let mut image = ShmImage::new(width, rows.count, width * 4)?;
        let strips = image
            .bytes_mut()
            .chunks_mut(width as usize * 4 * STRIP_ROWS);
        for (block, out) in rows.blocks.into_iter().zip(strips) {
            for (src, dst) in block.chunks_exact(3).zip(out.chunks_exact_mut(4)) {
                dst.copy_from_slice(&[src[2], src[1], src[0], 255]);
            }
        }
        Ok(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 120;
    const H: u32 = 200;
    const HEADER: u32 = 30;
    const FOOTER: u32 = 20;

    /// 伪随机“文字行”：每 12 行一组，组内有内容的行宽度和亮度各不相同，组间留白。
    fn page(height: u32) -> Vec<u8> {
        let mut seed = 0x9e37_79b9_u32;
        let mut rgb = vec![250u8; (W * height * 3) as usize];
        for y in 0..height {
            if y % 12 >= 8 {
                continue;
            }
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let len = 20 + seed % (W - 30);
            for x in 4..len {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let i = ((y * W + x) * 3) as usize;
                let v = (seed >> 24) as u8 & 0x7f;
                rgb[i..i + 3].copy_from_slice(&[v, v / 2, 255 - v]);
            }
        }
        rgb
    }

    /// 视口在页面偏移 `offset` 处的一帧，顶部和底部覆盖固定栏。
    fn frame(page: &[u8], offset: u32) -> Frame {
        let stride = (W * 3) as usize;
        let mut rgb = page[offset as usize * stride..(offset + H) as usize * stride].to_vec();
        for y in (0..HEADER).chain(H - FOOTER..H) {
            let shade = if y < HEADER { 40 } else { 90 };
            for x in 0..W {
                let i = ((y * W + x) * 3) as usize;
                let mark = if x % 17 == (y % 5) * 3 { 220 } else { shade };
                rgb[i..i + 3].copy_from_slice(&[mark, shade, shade]);
            }
        }
        Frame {
            width: W,
            height: H,
            rgb,
        }
    }

    /// 期望结果：第一帧的顶部栏 + 页面内容 + 最后一帧的底部栏。
    fn expected(page: &[u8], last: u32) -> Vec<u8> {
        let stride = (W * 3) as usize;
        let first = frame(page, 0);
        let end = frame(page, last);
        let mut rgb = first.rgb[..HEADER as usize * stride].to_vec();
        rgb.extend_from_slice(
            &page[HEADER as usize * stride..(last + H - FOOTER) as usize * stride],
        );
        rgb.extend_from_slice(&end.rgb[(H - FOOTER) as usize * stride..]);
        rgb
    }

    #[test]
    fn live_preview_matches_the_final_pixels_including_fixed_bars() {
        let rgb = page(900);
        let mut s = Stitcher::new();
        assert!(s.preview().is_none());
        for offset in [0, 40, 95, 149, 220] {
            s.push(frame(&rgb, offset));
            let p = s.preview().unwrap();
            assert_eq!(p.height, H + offset);
            assert!(p.thumb.width() <= 288 && p.thumb.height() <= 768);
            for (a, b) in p
                .thumb
                .data()
                .chunks_exact(4)
                .zip(expected(&rgb, offset).chunks_exact(3))
            {
                assert_eq!(&a[..3], b);
            }
        }
    }

    #[test]
    fn stitches_scrolling_content_between_fixed_bars() {
        let page = page(1200);
        let mut stitcher = Stitcher::new();
        assert_eq!(stitcher.push(frame(&page, 0)), Push::Started);
        assert_eq!(stitcher.push(frame(&page, 0)), Push::Unchanged);
        assert_eq!(stitcher.push(frame(&page, 37)), Push::Appended(37));
        assert_eq!(stitcher.push(frame(&page, 150)), Push::Appended(113));
        // 一次滚过整个滚动区域，没有重叠可匹配。
        assert_eq!(stitcher.push(frame(&page, 400)), Push::Lost);
        // 向上滚动同样没有向下的匹配，保持上一帧为基准。
        assert_eq!(stitcher.push(frame(&page, 100)), Push::Rewound);
        assert_eq!(stitcher.push(frame(&page, 260)), Push::Appended(110));
        assert_eq!(stitcher.push(frame(&page, 261)), Push::Appended(1));
        let (width, height, rgb) = stitcher.finish().unwrap();
        assert_eq!((width, height), (W, 261 + H));
        assert!(rgb == expected(&page, 261), "拼接内容与原页面不一致");
    }

    #[test]
    fn animated_header_and_blinking_caret_never_add_rows() {
        let rgb = page(1000);
        let mut s = Stitcher::new();
        let animated = |offset, shade| {
            let mut f = frame(&rgb, offset);
            for y in 0..HEADER {
                let i = ((y * W + 85) * 3) as usize;
                f.rgb[i..i + 12].fill(shade);
            }
            f
        };
        assert_eq!(s.push(frame(&rgb, 0)), Push::Started);
        for shade in [4, 90, 210, 180, 120, 20] {
            let mut f = animated(0, shade);
            for y in 101..127 {
                let i = ((y * W + 10) * 3) as usize;
                f.rgb[i..i + 6].fill(shade);
            }
            assert_eq!(s.push(f), Push::Unchanged);
        }
        assert_eq!(s.height(), H);
        for (offset, delta) in [(37, 37), (38, 1), (139, 101), (181, 42)] {
            assert_eq!(
                s.push(animated(offset, offset as u8)),
                Push::Appended(delta)
            );
        }
        assert!(s.finish().unwrap().2 == expected(&rgb, 181));
    }

    #[test]
    fn small_overlaps_need_distinct_matching_rows_and_gaps_do_not_advance() {
        let rgb = page(1600);
        let mut s = Stitcher::new();
        s.push(frame(&rgb, 0));
        // 滚动区域只有 150 行，剩余的 20 行中有清晰的不同特征。
        assert_eq!(s.push(frame(&rgb, 130)), Push::Appended(130));
        assert_eq!(s.push(frame(&rgb, 260)), Push::Appended(130));
        for offset in [800, 750, 690] {
            assert_eq!(s.push(frame(&rgb, offset)), Push::Lost);
            assert_eq!(s.height(), H + 260);
        }
        assert_eq!(s.push(frame(&rgb, 200)), Push::Rewound);
        assert_eq!(s.push(frame(&rgb, 260)), Push::Unchanged);
        assert_eq!(s.push(frame(&rgb, 316)), Push::Appended(56));
        assert_eq!(s.push(frame(&rgb, 520)), Push::Lost);
        assert_eq!(s.push(frame(&rgb, 520)), Push::Lost);
        assert_eq!(s.push(frame(&rgb, 420)), Push::Appended(104));
        // 成功追加后，同一帧相对于新基准已能匹配。
        assert_eq!(s.push(frame(&rgb, 520)), Push::Appended(100));
        assert!(s.finish().unwrap().2 == expected(&rgb, 520));
        let mut f = frame(&rgb, 0);
        let mut g = frame(&rgb, 500);
        for (f, start) in [(&mut f, H - FOOTER - 20), (&mut g, HEADER)] {
            for y in start..start + 20 {
                let i = (y * W * 3) as usize;
                f.rgb[i..i + (W * 3 / 2) as usize].fill(0);
                f.rgb[i + (W * 3 / 2) as usize..i + (W * 3) as usize].fill(255);
            }
        }
        let mut s = Stitcher::new();
        s.push(f);
        assert_eq!(s.push(g), Push::Lost, "单一重复横条不足以确认重叠");
    }

    #[test]
    fn similar_luminance_is_not_enough_to_join_different_pages() {
        let rgb = page(700);
        let tinted = |offset, color: [u8; 3]| {
            let mut f = frame(&rgb, offset);
            for y in HEADER..H - FOOTER {
                let a = ((y * W + W / 2) * 3) as usize;
                let b = ((y + 1) * W * 3) as usize;
                for pixel in f.rgb[a..b].chunks_exact_mut(3) {
                    pixel.copy_from_slice(&color);
                }
            }
            f
        };
        // 两种颜色换算后的亮度完全相同，单看灰度会错误追加 48 行。
        let red = [150, 0, 0];
        let green = [0, 77, 0];
        let mut s = Stitcher::new();
        s.push(tinted(0, red));
        let different = tinted(48, green);
        let same = tinted(48, red);
        assert_eq!(profile(&different).bins, profile(&same).bins);
        assert_eq!(s.push(different), Push::Lost);
        assert_eq!(s.height(), H);
        assert_eq!(s.push(same), Push::Appended(48));
    }

    #[test]
    fn narrow_log_column_with_hover_scrollbar_and_brightness_changes() {
        const WIDTH: usize = 640;
        const HEIGHT: usize = 460;
        // 绝大部分行都是同一底色，只有固定行距的 3 列提供位移证据。
        let make = |offset: usize, dim: u8| {
            let mut rgb = vec![245; WIDTH * HEIGHT * 3];
            for (y, row) in rgb.chunks_exact_mut(WIDTH * 3).enumerate() {
                let line = y + offset;
                if line % 23 < 15 {
                    let mut seed = (line as u32).wrapping_mul(2654435761);
                    for x in 0..3 {
                        let begin = (32 + x * 9) * 3;
                        row[begin..begin + 24].fill((seed as u8) & 127);
                        seed >>= 8;
                    }
                }
                if (180..203).contains(&y) {
                    for value in row.iter_mut() {
                        *value = value.saturating_sub(18);
                    }
                }
                if (offset / 4..offset / 4 + 60).contains(&y) {
                    row[(WIDTH - 9) * 3..].fill(90);
                }
                if dim != 0 {
                    for value in row.iter_mut() {
                        *value = value.saturating_sub(dim);
                    }
                }
            }
            Frame {
                width: WIDTH as u32,
                height: HEIGHT as u32,
                rgb,
            }
        };
        let mut s = Stitcher::new();
        s.push(make(0, 0));
        assert_eq!(s.push(make(0, 1)), Push::Unchanged);
        assert_eq!(s.push(make(46, 1)), Push::Appended(46));
        assert_eq!(s.push(make(91, 0)), Push::Appended(45));
        assert_eq!(s.push(make(705, 1)), Push::Lost);
        assert_eq!(s.push(make(41, 1)), Push::Rewound);
        assert_eq!(s.push(make(337, 1)), Push::Appended(246));
        assert_eq!(s.height(), HEIGHT as u32 + 337);
    }

    #[test]
    fn limits_keep_one_footer_and_never_restore_discarded_content() {
        let page = page(500);
        for extra in [0, 1, 25, 37, 56, 57, 58, 73, 74] {
            let mut s = Stitcher::with_limit(H + extra);
            s.push(frame(&page, 0));
            s.push(frame(&page, 37));
            s.push(frame(&page, 74));
            assert!(s.is_full());
            assert_eq!(s.height(), H + extra);
            assert_eq!(s.push(frame(&page, 111)), Push::Full);
            let img = s.finish_image().unwrap();
            assert_eq!(img.height(), H + extra);
            let reference = expected(&page, extra);
            for (index, pixel) in reference.chunks_exact(3).enumerate() {
                assert_eq!(
                    img.rgba(index as u32 % W, index as u32 / W),
                    [pixel[0], pixel[1], pixel[2], 255]
                );
            }
        }
    }

    #[test]
    fn real_height_cap_with_partial_last_scroll() {
        let page = page(MAX_HEIGHT + 400);
        let mut s = Stitcher::new();
        for offset in (0..MAX_HEIGHT).step_by(37) {
            s.push(frame(&page, offset));
            if s.is_full() {
                break;
            }
        }
        assert_eq!(s.height(), MAX_HEIGHT);
        let image = s.finish_image().unwrap();
        assert_eq!(image.height(), MAX_HEIGHT);
        assert_eq!(image.len(), MAX_HEIGHT as usize * W as usize * 4);
    }

    #[test]
    fn rejects_frames_with_different_size() {
        let page = page(400);
        let mut stitcher = Stitcher::new();
        stitcher.push(frame(&page, 0));
        let mut other = frame(&page, 10);
        other.height -= 1;
        other.rgb.truncate((W * other.height * 3) as usize);
        assert_eq!(stitcher.push(other), Push::Mismatch);
        assert_eq!(stitcher.height(), H);
    }

    #[test]
    fn blank_content_has_no_reliable_shift() {
        let blank = vec![250u8; (W * 600 * 3) as usize];
        let mut stitcher = Stitcher::new();
        stitcher.push(frame(&blank, 0));
        // 滚动区域全是空白，任何位移都同样“匹配”，不能凭空追加。
        let mut moved = frame(&blank, 50);
        moved.rgb[((HEADER + 5) * W * 3) as usize] = 0;
        assert_eq!(stitcher.push(moved), Push::Unchanged);
        assert_eq!(stitcher.height(), H);
    }
}
