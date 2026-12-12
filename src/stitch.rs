//! 长截图拼接：比较相邻两帧的行特征，求出内容向上滚动的像素数并追加新行。
//!
//! 每帧先找出与上一帧完全相同的顶部/底部行（吸顶标题栏、底部工具栏），只在中间的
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
    /// 与上一帧相比没有滚动。
    Unchanged,
    /// 找不到可靠的重叠：滚得太快、向上滚动或内容不连续；该帧被丢弃。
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

struct Profile {
    bins: Vec<[u8; BINS]>,
    detail: Vec<bool>,
}

fn profile(frame: &Frame) -> Profile {
    let width = frame.width as usize;
    let bins = BINS.min(width);
    let mut rows = Vec::with_capacity(frame.height as usize);
    let mut detail = Vec::with_capacity(frame.height as usize);
    for y in 0..frame.height {
        let row = frame.row(y);
        let mut out = [0u8; BINS];
        for (bin, value) in out.iter_mut().enumerate().take(bins) {
            let (start, end) = (bin * width / bins, (bin + 1) * width / bins);
            let sum: u32 = row[start * 3..end * 3]
                .chunks_exact(3)
                .map(|p| (u32::from(p[0]) * 77 + u32::from(p[1]) * 150 + u32::from(p[2]) * 29) >> 8)
                .sum();
            *value = (sum / (end - start).max(1) as u32) as u8;
        }
        let used = &out[..bins];
        let max = used.iter().max().copied().unwrap_or(0);
        let min = used.iter().min().copied().unwrap_or(0);
        rows.push(out);
        detail.push(max - min >= DETAIL);
    }
    Profile { bins: rows, detail }
}

fn row_cost(a: &[u8; BINS], b: &[u8; BINS]) -> u32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| u32::from(x.abs_diff(*y)))
        .sum()
}

/// 在两帧的滚动区域 `[top, bottom)` 中寻找内容上移量；返回 `None` 表示没有可靠匹配。
fn find_shift(
    prev: &Profile,
    cur: &Profile,
    top: usize,
    bottom: usize,
    bins: usize,
) -> Option<usize> {
    let span = bottom.saturating_sub(top);
    let min_overlap = (span / 8).max(24);
    let limit = TOLERANCE * bins as u32;
    let mut best: Option<(u64, usize)> = None;
    for shift in 1..span.saturating_sub(min_overlap) {
        let (mut cost, mut rows) = (0u64, 0usize);
        let overlap = span - shift;
        let budget = |rows: usize| u64::from(limit) * rows.max(MIN_ROWS) as u64;
        let mut rejected = false;
        for y in top..bottom - shift {
            if !prev.detail[y + shift] && !cur.detail[y] {
                continue;
            }
            cost += u64::from(row_cost(&prev.bins[y + shift], &cur.bins[y]));
            rows += 1;
            // 已累积的误差超过全部重叠行都允许的总量时提前放弃该位移。
            if cost > u64::from(limit) * overlap as u64 {
                rejected = true;
                break;
            }
        }
        if rejected || rows < MIN_ROWS || cost > budget(rows) {
            continue;
        }
        // 用每行平均误差比较不同位移；乘以 1024 保留小数。
        let score = cost * 1024 / rows as u64;
        if best.is_none_or(|(value, _)| score < value) {
            best = Some((score, shift));
        }
    }
    best.map(|(_, shift)| shift)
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

pub struct Stitcher {
    width: u32,
    frame_height: u32,
    /// 已拼接的 RGB 行。
    rows: Strips,
    limit: u32,
    /// 最近一次被接受的帧及其行特征。
    last: Option<(Frame, Profile)>,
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
            tail: 0,
            full: false,
        }
    }

    /// 当前拼接图的高度（含最后一帧尚未追加的底部行）。
    pub fn height(&self) -> u32 {
        self.rows.count + self.frame_height.saturating_sub(self.tail)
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
        let height = frame.height as usize;
        let limit = height * 2 / 5;
        let top = (0..height)
            .take_while(|&y| last.row(y as u32) == frame.row(y as u32))
            .count();
        if top == height {
            return Push::Unchanged;
        }
        let top = top.min(limit);
        let bottom = height
            - (0..height)
                .rev()
                .take_while(|&y| last.row(y as u32) == frame.row(y as u32))
                .count()
                .min(limit);
        let cur = profile(&frame);
        let bins = BINS.min(frame.width as usize);
        let Some(shift) = find_shift(last_profile, &cur, top, bottom, bins) else {
            return Push::Lost;
        };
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
        assert_eq!(stitcher.push(frame(&page, 100)), Push::Lost);
        assert_eq!(stitcher.push(frame(&page, 260)), Push::Appended(110));
        assert_eq!(stitcher.push(frame(&page, 261)), Push::Appended(1));
        let (width, height, rgb) = stitcher.finish().unwrap();
        assert_eq!((width, height), (W, 261 + H));
        assert!(rgb == expected(&page, 261), "拼接内容与原页面不一致");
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
        assert_eq!(stitcher.push(moved), Push::Lost);
    }
}
