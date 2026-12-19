//! 轻量级智能选区：截图完成后在后台分析一次，悬停时只查询缓存矩形。
//!
//! 分析分两层：整屏粗分析保留桌面、显示器和完整的大面板；每个合成器窗口再以自身
//! 矩形为边界单独分析，像素分辨率相对窗口而不是屏幕，因此按钮、输入框、列表行等
//! 小区域也能达到可检测的尺寸。两层候选共用同一套父子层级，滚轮仍可逐级切换。
#[path = "smart_select/content.rs"]
mod content;
use crate::{compositor::WindowSeed, core::RectPx, shm_image::ShmImage};
use std::{os::unix::net::UnixStream, sync::mpsc};

/// 一次性结果。先发送候选，再关闭写端，poll 即使在分析结束后才开始也能收到通知。
pub struct Pending {
    /// 首帧即可用于跨窗口悬停，CV 完成后再细化到控件。
    pub windows: Vec<Candidate>,
    pub result: mpsc::Receiver<Vec<Candidate>>,
    pub ready: UnixStream,
}

impl Pending {
    pub fn spawn(
        seeds: Vec<WindowSeed>,
        detect: impl FnOnce(&[WindowSeed]) -> Vec<Candidate> + Send + 'static,
    ) -> Result<Self, String> {
        let windows = seeds
            .iter()
            .enumerate()
            .map(|(i, seed)| Candidate {
                rect: seed.preferred,
                quality: 1.,
                seed: true,
                primary: i == 0,
                layer: layer(seeds.as_slice(), i),
            })
            .collect();
        let (ready, signal) = UnixStream::pair().map_err(|e| e.to_string())?;
        let (tx, result) = mpsc::channel();
        std::thread::Builder::new()
            .name("babry-select".into())
            .spawn(move || {
                let _ = tx.send(detect(&seeds));
                drop(signal);
            })
            .map_err(|e| format!("无法启动选区分析: {e}"))?;
        Ok(Self {
            windows,
            result,
            ready,
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct Line {
    position: usize,
    score: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    pub rect: RectPx,
    pub quality: f32,
    pub seed: bool,
    /// 焦点窗口：首帧和后台分析完成后的默认选择。
    pub primary: bool,
    /// 0 为桌面和平铺窗口，浮窗及其内部候选共享更高的层级。
    pub layer: usize,
}

/// 分析参数。整屏和窗口的分析分辨率、阈值和最小尺寸必须分别设定：
/// 整屏要过滤桌面噪声，窗口内则要保留小控件。
#[derive(Clone, Copy)]
struct Profile {
    max_dimension: u32,
    /// 梯度直方图中作为阈值的高分位数百分比。
    percentile: u32,
    floor: u8,
    min_line: f32,
    max_lines: usize,
    /// 线对最小间距的分母，越小允许越密的线条。
    min_gap_div: u32,
    /// 候选最小边长的分母。
    min_rect_div: u32,
    weakest: f32,
    average: f32,
    flat_div: u32,
    flat_min_area: u32,
    flat_min_w: usize,
    flat_min_h: usize,
    /// 是否把分析边界（窗口边框）当成真实边缘。
    bounds_edges: bool,
    /// 是否用相邻分隔线生成整宽行 / 整高列。
    bands: bool,
    band_min_ratio: f32,
    base_quality: f32,
}

const SCREEN: Profile = Profile {
    max_dimension: 800,
    percentile: 10,
    floor: 20,
    min_line: 0.06,
    max_lines: 24,
    min_gap_div: 12,
    min_rect_div: 40,
    weakest: 0.55,
    average: 0.68,
    flat_div: 2500,
    flat_min_area: 120,
    flat_min_w: 12,
    flat_min_h: 10,
    bounds_edges: false,
    bands: false,
    band_min_ratio: 0.0,
    base_quality: 0.5,
};

const WINDOW: Profile = Profile {
    max_dimension: 768,
    percentile: 8,
    floor: 12,
    min_line: 0.04,
    max_lines: 18,
    min_gap_div: 40,
    min_rect_div: 60,
    weakest: 0.45,
    average: 0.56,
    flat_div: 3000,
    flat_min_area: 90,
    flat_min_w: 8,
    flat_min_h: 6,
    bounds_edges: true,
    bands: true,
    band_min_ratio: 0.02,
    base_quality: 0.55,
};

/// 在不引入 image/imageproc 的前提下，从边缘和纯色区域生成候选矩形。
/// `seeds` 是合成器能提供的窗口几何，第一个元素是焦点窗口。
pub fn detect(image: &ShmImage, seeds: &[RectPx]) -> Vec<Candidate> {
    let wrapped: Vec<WindowSeed> = seeds.iter().copied().map(WindowSeed::plain).collect();
    detect_windows(image, &wrapped)
}

fn layer(seeds: &[WindowSeed], index: usize) -> usize {
    if seeds[index].floating {
        seeds.len() - index
    } else {
        0
    }
}

fn window_candidates(
    items: &mut Vec<Candidate>,
    seeds: &[WindowSeed],
    index: usize,
    inner: RectPx,
    bounds: RectPx,
    quality: f32,
) {
    let seed = seeds[index];
    let outer = WindowSeed::outer_for(inner, seed.outer_pad, bounds);
    let (preferred, alternate) = if seed.prefer_outer {
        (outer, inner)
    } else {
        (inner, outer)
    };
    let preferred = Candidate {
        rect: preferred,
        quality: if outer == inner { quality } else { 0.94 },
        seed: true,
        primary: index == 0,
        layer: layer(seeds, index),
    };
    items.push(preferred);
    if outer != inner {
        items.push(Candidate {
            rect: alternate,
            quality: 0.88,
            primary: false,
            ..preferred
        });
    }
}

/// 结合合成器窗口内容与可选外扩边框，生成精确到原图 1px 的候选矩形集合。
pub fn detect_windows(image: &ShmImage, seeds: &[WindowSeed]) -> Vec<Candidate> {
    let (width, height) = (image.width(), image.height());
    let full = RectPx::new(0, 0, width, height);
    if width < 8 || height < 8 {
        let mut fallback = Vec::new();
        for (index, seed) in seeds.iter().enumerate() {
            let inner = seed.inner.clamp_to(full);
            window_candidates(&mut fallback, seeds, index, inner, full, 0.92);
        }
        return fallback;
    }
    let global = Grid::new(image, full, SCREEN);
    let (mut candidates, snapped_inners) = global.snap_window_seeds(seeds);
    // 窗口内部分析：基于对齐后的纯窗口内容区域以窗口尺寸归一化，细小的控件不会在整屏缩小时消失。
    let mut analyzed: Vec<_> = snapped_inners
        .into_iter()
        .filter(|(rect, _)| rect.width >= 48 && rect.height >= 48)
        .filter(|(rect, z)| {
            *z > 0 || rect.width < width * 98 / 100 || rect.height < height * 98 / 100
        })
        .collect();
    // 重叠或堆叠窗口可能被其他候选隔开，按原顺序只分析一次。
    // 完全被一个浮窗盖住的下层窗口不再重复分析相同的截图像素。
    let overlays: Vec<_> = analyzed.iter().copied().filter(|(_, z)| *z > 0).collect();
    let mut seen = std::collections::HashSet::new();
    analyzed.retain(|&(r, z)| {
        !overlays
            .iter()
            .any(|&(cover, top)| top > z && contains_rect(cover, r))
            && seen.insert((r.x, r.y, r.width, r.height, z))
    });
    // 精修前预留三倍名额用于去重，整屏和窗口均分。单个网格最多占两倍，
    // 多窗口平铺时仍给每个窗口至少四分之一份，避免挤掉其他窗口的小控件。
    let budget =
        (3 * MAX_CANDIDATES / (1 + analyzed.len())).clamp(MAX_CANDIDATES / 4, 2 * MAX_CANDIDATES);
    if analyzed.is_empty() {
        candidates.extend(global.refined_regions(budget, true));
    } else {
        let workers = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(4)
            .min(1 + analyzed.len());
        if workers <= 1 {
            candidates.extend(global.refined_regions(budget, false));
            drop(global);
            for (rect, z) in analyzed {
                let mut local = Grid::new(image, rect, WINDOW).refined_regions(budget, true);
                for item in &mut local {
                    item.layer = z;
                }
                candidates.extend(local);
            }
        } else {
            let total = 1 + analyzed.len();
            let next = std::sync::atomic::AtomicUsize::new(0);
            let slots: Vec<std::sync::Mutex<Vec<Candidate>>> = (0..total)
                .map(|_| std::sync::Mutex::new(Vec::new()))
                .collect();
            let global_ref = &global;
            let analyzed_ref = &analyzed;
            let slots_ref = &slots;
            let run_tasks = || {
                loop {
                    let task = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if task >= total {
                        break;
                    }
                    let items = if task == 0 {
                        global_ref.refined_regions(budget, false)
                    } else {
                        let (rect, z) = analyzed_ref[task - 1];
                        let mut local = Grid::new(image, rect, WINDOW).refined_regions(budget, true);
                        for item in &mut local {
                            item.layer = z;
                        }
                        local
                    };
                    if let Ok(mut slot) = slots_ref[task].lock() {
                        *slot = items;
                    }
                }
            };
            std::thread::scope(|scope| {
                for _ in 1..workers {
                    scope.spawn(run_tasks);
                }
                run_tasks();
            });
            drop(global);
            for slot in slots {
                if let Ok(items) = slot.into_inner() {
                    candidates.extend(items);
                }
            }
        }
    }
    content::add_tables(image, &mut candidates);
    deduplicate(&mut candidates);
    limit_candidates(&mut candidates, full, MAX_CANDIDATES);
    candidates.sort_by_key(area);
    candidates
}

const MAX_CANDIDATES: usize = 768;

fn area(c: &Candidate) -> u64 {
    u64::from(c.rect.width) * u64::from(c.rect.height)
}

/// 只在超额时取舍。窗口本身（包括边框和内容两种尺寸）始终优先。
/// 按中心位置分成 8×8 格，先取每格最小的控件，再取每格第二小的控件，依此类推。
fn limit_candidates(items: &mut Vec<Candidate>, bounds: RectPx, limit: usize) {
    if items.len() <= limit {
        return;
    }
    items.sort_by_key(area);
    let mut counts = [0usize; 64];
    let mut seeds = 0;
    let mut ranked = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let rank = if item.seed {
            seeds += 1;
            0
        } else {
            let r = item.rect;
            let x = (r.x - bounds.x) as u64 + u64::from(r.width / 2);
            let y = (r.y - bounds.y) as u64 + u64::from(r.height / 2);
            let col = (8 * x / u64::from(bounds.width)).min(7);
            let row = (8 * y / u64::from(bounds.height)).min(7);
            let count = &mut counts[(row * 8 + col) as usize];
            *count += 1;
            *count
        };
        ranked.push((rank, index));
    }
    let keep = limit.max(seeds);
    if keep >= ranked.len() {
        return;
    }
    // 只对名额内的索引恢复面积顺序，从前向后压缩时不会覆盖尚未读取的候选。
    let (selected, _, _) = ranked.select_nth_unstable(keep);
    selected.sort_unstable_by_key(|&(_, index)| index);
    for (dest, &(_, src)) in selected.iter().enumerate() {
        items[dest] = items[src];
    }
    items.truncate(keep);
}

fn hit(c: &Candidate, p: crate::core::PointPx) -> bool {
    c.rect.contains(p) && (c.seed || c.quality >= 0.52)
}

pub fn at(candidates: &[Candidate], point: (f32, f32), fallback: RectPx) -> RectPx {
    let p = crate::core::PointPx {
        x: point.0,
        y: point.1,
    };
    candidates
        .iter()
        .filter(|c| hit(c, p))
        .min_by(|a, b| {
            b.layer
                .cmp(&a.layer)
                .then_with(|| candidate_rank(a).total_cmp(&candidate_rank(b)))
        })
        .map_or(fallback, |c| c.rect)
}

/// 仅在滚轮操作时构造指针下的一条嵌套路径。两个相交但互不包含的
/// 候选不能同时成为父节点，否则来回滚一格会落到不同控件。
fn hierarchy(
    candidates: &[Candidate],
    point: (f32, f32),
    current: RectPx,
    bounds: RectPx,
) -> Vec<RectPx> {
    let p = crate::core::PointPx {
        x: point.0,
        y: point.1,
    };
    let mut hits: Vec<_> = candidates.iter().filter(|c| hit(c, p)).collect();
    let z = hits.iter().map(|c| c.layer).max().unwrap_or(0);
    hits.retain(|c| c.layer == z);
    let best = hits
        .iter()
        .min_by(|a, b| candidate_rank(a).total_cmp(&candidate_rank(b)))
        .map_or(bounds, |c| c.rect);
    hits.retain(|c| c.seed || c.quality >= 0.72 || c.rect == best || c.rect == current);
    hits.sort_by_key(|c| area(c));
    let pivot = if current != bounds && hits.iter().any(|c| c.rect == current) {
        current
    } else {
        best
    };
    let mut path = vec![pivot];
    let mut child = pivot;
    for c in hits.iter().rev() {
        if c.rect != child && contains_rect(child, c.rect) {
            child = c.rect;
            path.push(child);
        }
    }
    path.reverse();
    let mut parent = pivot;
    for c in hits {
        if c.rect != parent && contains_rect(c.rect, parent) {
            parent = c.rect;
            path.push(parent);
        }
    }
    if parent != bounds {
        path.push(bounds);
    }
    path
}

pub fn step(
    candidates: &[Candidate],
    point: (f32, f32),
    current: RectPx,
    bounds: RectPx,
    direction: i32,
) -> RectPx {
    Cursor::default().step(candidates, point, current, bounds, direction)
}

fn contains_rect(parent: RectPx, child: RectPx) -> bool {
    parent.x <= child.x
        && parent.y <= child.y
        && parent.right() >= child.right()
        && parent.bottom() >= child.bottom()
}

#[derive(Default)]
pub struct Cursor {
    anchor: Option<(f32, f32)>,
    manual: bool,
    path: Vec<RectPx>,
}

impl Cursor {
    /// 从最小区域起计数，沿用滚轮实际经过的路径。
    pub fn level(&self, current: RectPx) -> Option<(usize, usize)> {
        let n = self.path.len();
        if n < 2 {
            return None;
        }
        self.path
            .iter()
            .position(|r| *r == current)
            .map(|i| (i + 1, n))
    }

    pub fn candidates_changed(&mut self) {
        self.path.clear();
        if !self.manual {
            self.anchor = None;
        }
    }

    pub fn hover(
        &mut self,
        candidates: &[Candidate],
        point: (f32, f32),
        current: RectPx,
        bounds: RectPx,
    ) -> RectPx {
        self.hover_scaled(candidates, point, current, bounds, 1.)
    }

    pub fn hover_scaled(
        &mut self,
        candidates: &[Candidate],
        point: (f32, f32),
        current: RectPx,
        bounds: RectPx,
        scale: f32,
    ) -> RectPx {
        let inside = current.contains(crate::core::PointPx {
            x: point.0,
            y: point.1,
        });
        if let Some((x, y)) = self.anchor {
            let distance = (x - point.0).hypot(y - point.1);
            // 锚点不随抖动前移，慢速移动越过阈值后仍可切换。
            if (self.manual && inside && distance <= 24. * scale)
                || (!self.manual && distance <= 2. * scale)
            {
                return current;
            }
        }
        self.manual = false;
        self.anchor = Some(point);
        let next = at(candidates, point, bounds);
        // 同一区域内移动时复用路径。离开手动层级时也要重新定位最内层。
        if next != current || self.path.first() != Some(&next) {
            self.path = hierarchy(candidates, point, next, bounds);
        }
        next
    }

    pub fn step(
        &mut self,
        candidates: &[Candidate],
        point: (f32, f32),
        current: RectPx,
        bounds: RectPx,
        direction: i32,
    ) -> RectPx {
        if direction == 0 {
            return current;
        }
        // 即使滚动时鼠标略微挪动，只要仍在原路径最内层就可原路返回。
        let same_path = self.path.first().is_some_and(|r| {
            r.contains(crate::core::PointPx {
                x: point.0,
                y: point.1,
            }) && (self.anchor == Some(point) || at(candidates, point, bounds) == *r)
        });
        if !same_path {
            self.path = hierarchy(candidates, point, current, bounds);
        }
        self.manual = true;
        self.anchor = Some(point);
        let Some(i) = self.path.iter().position(|r| *r == current) else {
            return at(candidates, point, bounds);
        };
        let next = if direction > 0 {
            i + 1
        } else {
            i.saturating_sub(1)
        };
        self.path.get(next).copied().unwrap_or(current)
    }
}
struct Span {
    start: usize,
    end: usize,
    support: Vec<f32>,
}

fn spans(
    lines: &[Line],
    cross: &[Line],
    gap: usize,
    measure: impl Fn(usize, usize, usize) -> f32,
) -> Vec<Span> {
    let mut result = Vec::new();
    for (start, a) in lines.iter().enumerate() {
        for (end, b) in lines.iter().enumerate() {
            if b.position > a.position + gap {
                let support = cross
                    .iter()
                    .map(|line| measure(line.position, a.position, b.position))
                    .collect();
                result.push(Span {
                    start,
                    end,
                    support,
                });
            }
        }
    }
    result
}

/// 一张降采样后的分析图。所有坐标都是相对 `bounds` 的局部坐标。
struct Grid<'a> {
    image: &'a ShmImage,
    bounds: RectPx,
    aw: usize,
    ah: usize,
    rgb: Vec<[u8; 3]>,
    gx: Vec<u8>,
    gy: Vec<u8>,
    threshold: u8,
    profile: Profile,
}

impl<'a> Grid<'a> {
    fn new(image: &'a ShmImage, bounds: RectPx, profile: Profile) -> Self {
        let bounds = bounds.clamp_to(RectPx::new(0, 0, image.width(), image.height()));
        let bw = bounds.width.max(1) as usize;
        let bh = bounds.height.max(1) as usize;
        let scale = (profile.max_dimension as f32 / bw.max(bh) as f32).min(1.0);
        let aw = ((bw as f32 * scale).round() as usize).clamp(4, bw);
        let ah = ((bh as f32 * scale).round() as usize).clamp(4, bh);
        let mut luma = vec![0u8; aw * ah];
        let mut rgb = vec![[0u8; 3]; aw * ah];
        let bytes = image.bytes();
        let stride = image.stride() as usize;
        let row_bytes = image.width() as usize * 4;
        let col_offsets: Vec<usize> = (0..aw)
            .map(|x| (bounds.x as usize + x * bw / aw) * 4)
            .collect();
        for y in 0..ah {
            let sy = bounds.y as usize + y * bh / ah;
            let src_row = &bytes[sy * stride..sy * stride + row_bytes];
            let rgb_row = &mut rgb[y * aw..(y + 1) * aw];
            let luma_row = &mut luma[y * aw..(y + 1) * aw];
            for ((dst_rgb, dst_luma), &off) in rgb_row
                .iter_mut()
                .zip(luma_row.iter_mut())
                .zip(col_offsets.iter())
            {
                let (b, g, r) = (src_row[off], src_row[off + 1], src_row[off + 2]);
                *dst_rgb = [r, g, b];
                *dst_luma =
                    ((u16::from(r) * 54 + u16::from(g) * 183 + u16::from(b) * 19) / 256) as u8;
            }
        }
        let mut gx = vec![0u8; aw * ah];
        let mut gy = vec![0u8; aw * ah];
        let mut histogram = [0u32; 256];
        for y in 1..ah - 1 {
            let prev_row = &luma[(y - 1) * aw..y * aw];
            let curr_row = &luma[y * aw..(y + 1) * aw];
            let next_row = &luma[(y + 1) * aw..(y + 2) * aw];
            let gx_row = &mut gx[y * aw..(y + 1) * aw];
            let gy_row = &mut gy[y * aw..(y + 1) * aw];
            for x in 1..aw - 1 {
                let dx = curr_row[x + 1].abs_diff(curr_row[x - 1]);
                let dy = next_row[x].abs_diff(prev_row[x]);
                gx_row[x] = dx;
                gy_row[x] = dy;
                histogram[usize::from(dx.max(dy))] += 1;
            }
        }
        let mut seen = 0u32;
        let target = ((aw * ah) as u32 * profile.percentile / 100).max(1);
        let mut threshold = profile.floor;
        for value in (0..=255).rev() {
            seen += histogram[value];
            if seen >= target {
                threshold = threshold.max(value as u8 / 2);
                break;
            }
        }
        drop(luma);
        Self {
            image,
            bounds,
            aw,
            ah,
            rgb,
            gx,
            gy,
            threshold,
            profile,
        }
    }

    fn region(&self, left: usize, top: usize, right: usize, bottom: usize) -> RectPx {
        let sx = self.bounds.width as f32 / self.aw as f32;
        let sy = self.bounds.height as f32 / self.ah as f32;
        let x = self.bounds.x + (left as f32 * sx).round() as i32;
        let y = self.bounds.y + (top as f32 * sy).round() as i32;
        let right = self.bounds.x + (right as f32 * sx).round() as i32;
        let bottom = self.bounds.y + (bottom as f32 * sy).round() as i32;
        RectPx::new(x, y, (right - x).max(1) as u32, (bottom - y).max(1) as u32)
            .clamp_to(self.bounds)
    }

    /// 水平边：支持度在整条边跨度上取样；窗口边界本身是真实边缘。
    fn support_horizontal(&self, row: usize, left: usize, right: usize) -> f32 {
        if self.profile.bounds_edges && (row == 0 || row + 1 >= self.ah) {
            return 1.0;
        }
        side_support(&self.gy, self.aw, self.ah, row, left, right, self.threshold)
    }

    fn support_vertical(&self, column: usize, top: usize, bottom: usize) -> f32 {
        if self.profile.bounds_edges && (column == 0 || column + 1 >= self.aw) {
            return 1.0;
        }
        side_support_vertical(
            &self.gx,
            self.aw,
            self.ah,
            column,
            top,
            bottom,
            self.threshold,
        )
    }

    fn refined_regions(&self, budget: usize, content: bool) -> Vec<Candidate> {
        let mut enclosed = Vec::new();
        let mut regions = self.regions(&mut enclosed);
        regions.retain(|c| c.quality >= 0.5);
        limit_candidates(&mut regions, self.bounds, budget);
        let radius = (self.bounds.width as f32 / self.aw as f32).ceil() as i32 + 2;
        refine_regions(self.image, &mut regions, radius, self.bounds);
        if content {
            self.add_text_blocks(&mut regions, &enclosed);
        }
        regions
    }

    fn regions(&self, enclosed: &mut Vec<RectPx>) -> Vec<Candidate> {
        let h_scores = line_scores(&self.gy, self.aw, self.ah, self.threshold, true);
        let v_scores = line_scores(&self.gx, self.aw, self.ah, self.threshold, false);
        let mut h_lines = local_lines(&h_scores, 2, self.profile.min_line);
        let mut v_lines = local_lines(&v_scores, 2, self.profile.min_line);
        h_lines.truncate(self.profile.max_lines);
        v_lines.truncate(self.profile.max_lines);
        if self.profile.bounds_edges {
            // 贴着窗口边框的侧栏、工具栏没有内部边缘，把边界当成一条线。
            h_lines.push(Line {
                position: 0,
                score: 1.0,
            });
            h_lines.push(Line {
                position: self.ah - 1,
                score: 1.0,
            });
            v_lines.push(Line {
                position: 0,
                score: 1.0,
            });
            v_lines.push(Line {
                position: self.aw - 1,
                score: 1.0,
            });
            h_lines.sort_by_key(|line| line.position);
            h_lines.dedup_by_key(|line| line.position);
            v_lines.sort_by_key(|line| line.position);
            v_lines.dedup_by_key(|line| line.position);
        }
        let mut candidates = Vec::new();
        let min_w = (self.aw / self.profile.min_gap_div.max(1) as usize).max(4);
        let min_h = (self.ah / self.profile.min_gap_div.max(1) as usize).max(4);
        let min_rect_w = (self.bounds.width / self.profile.min_rect_div.max(1)) as usize;
        let min_rect_h = (self.bounds.height / self.profile.min_rect_div.max(1)) as usize;
        // 同一条边可与多条对边组合。按跨度缓存其支持度，每条边只遍历一次像素。
        let widths = spans(&v_lines, &h_lines, min_w, |row, left, right| {
            self.support_horizontal(row, left, right)
        });
        let heights = spans(&h_lines, &v_lines, min_h, |column, top, bottom| {
            self.support_vertical(column, top, bottom)
        });
        for h in &heights {
            let top = h_lines[h.start];
            let bottom = h_lines[h.end];
            for w in &widths {
                let left = v_lines[w.start];
                let right = v_lines[w.end];
                if !self.profile.bounds_edges && (top.position == 0 || left.position == 0) {
                    continue;
                }
                let sides = [
                    w.support[h.start],
                    w.support[h.end],
                    h.support[w.start],
                    h.support[w.end],
                ];
                let weakest = sides.iter().copied().fold(1.0_f32, f32::min);
                let average = sides.iter().sum::<f32>() / 4.0;
                if weakest < self.profile.weakest || average < self.profile.average {
                    continue;
                }
                let rect =
                    self.region(left.position, top.position, right.position, bottom.position);
                if rect.width as usize <= min_rect_w
                    || rect.height as usize <= min_rect_h
                    || rect.width > self.bounds.width * 995 / 1000
                    || rect.height > self.bounds.height * 995 / 1000
                {
                    continue;
                }
                candidates.push(Candidate {
                    rect,
                    quality: (self.profile.base_quality + average * 0.45).min(0.95),
                    seed: false,
                    primary: false,
                    layer: 0,
                });
            }
        }
        if self.profile.bands {
            candidates.extend(self.bands(&h_lines, &v_lines));
        }
        let flat = self.flat_regions(enclosed);
        // 长分隔线会把相邻卡片中恰好等高的元素拼成横跨两列的伪区域。
        // 已有完整的背景矩形时，去掉只沿单轴向外延伸的组合框。
        if candidates.len() <= MAX_CANDIDATES && flat.len() <= 128 {
            candidates.retain(|c| {
                !flat.iter().any(|f| {
                    let (a, b) = (c.rect, f.rect);
                    let near = |x: i32, y: i32| x.abs_diff(y) <= 4;
                    f.quality >= 0.8
                        && near(a.y, b.y)
                        && near(a.bottom(), b.bottom())
                        && a.x <= b.x + 4
                        && a.right() >= b.right() - 4
                        && a.width > b.width + 8
                })
            });
        }
        candidates.extend(flat);
        candidates
    }

    /// 相邻两条长分隔线之间通常就是一行列表、一条工具栏或一列侧栏。
    /// 四边枚举要求四条边都成立，会漏掉这类只有一条共有分隔线的区域。
    fn bands(&self, h_lines: &[Line], v_lines: &[Line]) -> Vec<Candidate> {
        let mut result = Vec::new();
        let min_w = (self.aw as f32 * self.profile.band_min_ratio).max(3.0) as usize;
        let min_h = (self.ah as f32 * self.profile.band_min_ratio).max(3.0) as usize;
        let mut rows: Vec<&Line> = h_lines.iter().collect();
        rows.sort_by_key(|line| line.position);
        for pair in rows.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let height = b.position.saturating_sub(a.position);
            if height < min_h || height * 10 > self.ah * 9 {
                continue;
            }
            result.push(Candidate {
                rect: self.region(0, a.position, self.aw, b.position),
                quality: self.profile.base_quality + 0.25 * a.score.min(b.score),
                seed: false,
                primary: false,
                layer: 0,
            });
        }
        let mut columns: Vec<&Line> = v_lines.iter().collect();
        columns.sort_by_key(|line| line.position);
        for pair in columns.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let width = b.position.saturating_sub(a.position);
            if width < min_w || width * 10 > self.aw * 9 {
                continue;
            }
            result.push(Candidate {
                rect: self.region(a.position, 0, b.position, self.ah),
                quality: self.profile.base_quality + 0.25 * a.score.min(b.score),
                seed: false,
                primary: false,
                layer: 0,
            });
        }
        result
    }

    /// 颜色一致的连通区域：面板、输入框、按钮和代码块通常是纯色背景上的文字。
    /// 外接矩形需要被区域本身大面积填充，且四条边都由区域像素构成，排除不规则色块。
    fn flat_regions(&self, holes: &mut Vec<RectPx>) -> Vec<Candidate> {
        let (aw, ah) = (self.aw, self.ah);
        let n = aw * ah;
        let mut parent = Vec::with_capacity(n);
        let similar = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 3);
        // 扫描到当前像素时，左侧和上方已经有标签。仅在两者标签不同时才需要合并。
        for y in 0..ah {
            for x in 0..aw {
                let i = y * aw + x;
                let left = (x > 0 && similar(self.rgb[i], self.rgb[i - 1])).then(|| parent[i - 1]);
                let above =
                    (y > 0 && similar(self.rgb[i], self.rgb[i - aw])).then(|| parent[i - aw]);
                let label = match (left, above) {
                    (Some(a), Some(b)) if a != b => {
                        let a = find(&mut parent, a);
                        let b = find(&mut parent, b);
                        parent[a.max(b) as usize] = a.min(b);
                        a.min(b)
                    }
                    (Some(id), _) | (_, Some(id)) => id,
                    _ => i as u32,
                };
                parent.push(label);
            }
        }
        // 上面总将较大编号合并到较小编号。顺序扫描时，父节点已换成紧凑编号，
        // 一次查表即可找到最终区域，计数表也只需为实际连通域分配空间。
        let mut counts = Vec::new();
        for i in 0..n {
            let previous = parent[i] as usize;
            if previous == i {
                parent[i] = counts.len() as u32;
                counts.push(1u32);
            } else {
                let id = parent[previous];
                parent[i] = id;
                counts[id as usize] += 1;
            }
        }
        let min_pixels = (n as u32 / self.profile.flat_div.max(1)).max(self.profile.flat_min_area);
        // (根, 像素数, 左, 上, 右, 下)
        let mut regions: Vec<(u32, u32, usize, usize, usize, usize)> = Vec::new();
        for (root, slot) in counts.iter_mut().enumerate() {
            if *slot >= min_pixels {
                regions.push((root as u32, *slot, usize::MAX, usize::MAX, 0, 0));
                // 合格区域的计数槽改存紧凑编号（最高位作标记）。
                *slot = (regions.len() - 1) as u32 | 0x8000_0000;
            }
        }
        for (y, row) in parent.chunks_exact(aw).enumerate() {
            let mut x = 0;
            for run in row.chunk_by(|a, b| a == b) {
                let id = counts[run[0] as usize];
                if id & 0x8000_0000 != 0 {
                    let region = &mut regions[(id & 0x7fff_ffff) as usize];
                    region.2 = region.2.min(x);
                    region.3 = region.3.min(y);
                    region.4 = region.4.max(x + run.len() - 1);
                    region.5 = y;
                }
                x += run.len();
            }
        }
        let mut result = Vec::new();
        for &(root, count, left, top, right, bottom) in &regions {
            let (w, h) = (right + 1 - left, bottom + 1 - top);
            if w < self.profile.flat_min_w
                || h < self.profile.flat_min_h
                || (w * 100 >= aw * 97 && h * 100 >= ah * 97)
            {
                continue;
            }
            let fill = count as f32 / (w * h) as f32;
            if fill < 0.2 {
                continue;
            }
            let member = |x: usize, y: usize| parent[y * aw + x] == root;
            let row = |y: usize| (left..=right).filter(|&x| member(x, y)).count() as f32 / w as f32;
            let column =
                |x: usize| (top..=bottom).filter(|&y| member(x, y)).count() as f32 / h as f32;
            // 最外一圈可能是抗锯齿或圆角，同时检查内缩一像素的行列。
            let sides = [
                row(top).max(row((top + 1).min(bottom))),
                row(bottom).max(row(bottom.saturating_sub(1).max(top))),
                column(left).max(column((left + 1).min(right))),
                column(right).max(column(right.saturating_sub(1).max(left))),
            ];
            let weakest = sides.iter().copied().fold(1.0_f32, f32::min);
            let average = sides.iter().sum::<f32>() / 4.0;
            if weakest < 0.35 || average < 0.6 {
                continue;
            }
            let start = holes.len();
            if w >= 64 && h >= 40 {
                self.enclosed_content([left, top, right, bottom], member, holes);
            }
            if fill < 0.5 && start == holes.len() {
                continue;
            }
            result.extend(holes[start..].iter().map(|&rect| Candidate {
                rect,
                quality: 0.95,
                seed: false,
                primary: false,
                layer: 0,
            }));
            result.push(Candidate {
                rect: self.region(left, top, right + 1, bottom + 1),
                quality: (self.profile.base_quality + fill * 0.2 + average * 0.25).min(0.95),
                seed: false,
                primary: false,
                layer: 0,
            });
        }
        result
    }

    /// 合成器给的窗口尺寸是准确的，只有位置可能因顶栏、滚动偏移而偏差；
    /// 先在粗网格做大范围平移定位，再回到原图以 1px 步长联合对齐内容与外围边框。
    fn snap_window_seeds(&self, seeds: &[WindowSeed]) -> (Vec<Candidate>, Vec<(RectPx, usize)>) {
        let (width, height) = (self.image.width(), self.image.height());
        let full = RectPx::new(0, 0, width, height);
        let step_x = (width as f32 / self.aw as f32).ceil() as i32;
        let step_y = (height as f32 / self.ah as f32).ceil() as i32;
        let mut candidates = Vec::new();
        let mut inners = Vec::new();
        let mut tiled_anchor: Option<(RectPx, RectPx)> = None;
        for (index, window_seed) in seeds.iter().enumerate() {
            let rect = window_seed.inner.clamp_to(full);
            if rect.width <= 8 || rect.height <= 8 {
                continue;
            }
            if window_seed.exact_position {
                inners.push((rect, layer(seeds, index)));
                window_candidates(&mut candidates, seeds, index, rect, full, 0.96);
                continue;
            }
            // 横向滚动时，左右只露出一截的列没有成对的竖边。保持屏幕
            // 截断边不动，等高且同行的列沿用已对齐的平铺窗口纵坐标，
            // 避免把顶栏或邻窗的焦点框误认为该列的边缘。
            if let Some((original, aligned)) = tiled_anchor
                && rect.y == original.y
                && rect.height == original.height
                && (rect.x == 0 || rect.right() == full.right())
            {
                let clipped = RectPx::new(rect.x, aligned.y, rect.width, rect.height);
                inners.push((clipped, layer(seeds, index)));
                window_candidates(&mut candidates, seeds, index, clipped, full, 0.92);
                continue;
            }
            let to_analysis = |v: i32, full_dim: u32, analysis: usize| {
                ((v.max(0) as f32 / full_dim as f32 * analysis as f32).round() as usize)
                    .min(analysis - 1)
            };
            let sides = [
                to_analysis(rect.x, width, self.aw),
                to_analysis(rect.y, height, self.ah),
                to_analysis(rect.right(), width, self.aw),
                to_analysis(rect.bottom(), height, self.ah),
            ];
            // 只有焦点窗口的 x/y 位置必须完全可靠：niri 的居中模式、顶栏高度、
            // 列间距都可能和重建假设不同，因此在整屏范围搜索平移量。其他窗口
            // 相对焦点窗口只差累积的间距误差，附近搜索即可。
            let radius = if index == 0 {
                self.aw.max(self.ah) as i32
            } else {
                (self.aw.max(self.ah) / 20).max(4) as i32
            };
            let support = |trial: [usize; 4], side: usize| {
                seed_support(
                    &self.gx,
                    &self.gy,
                    self.aw,
                    self.ah,
                    trial,
                    self.threshold,
                    side,
                )
            };
            // 左右、上下两组边互相独立，可以分别求最佳平移量。
            let shift = |axis: usize| {
                let (first, second) = (axis, axis + 2);
                let base = support(sides, first) + support(sides, second);
                let mut best = (base, 0i32);
                for delta in -radius..=radius {
                    let a = sides[first] as i32 + delta;
                    let b = sides[second] as i32 + delta;
                    let limit = if axis == 0 { self.aw } else { self.ah } as i32;
                    if a < 0 || b >= limit || b - a < 8 {
                        continue;
                    }
                    let mut trial = sides;
                    trial[first] = a as usize;
                    trial[second] = b as usize;
                    let first_score = support(trial, first);
                    let second_score = support(trial, second);
                    // 屏幕截断边只有假定分数。对边也无图像证据时，保留合成器位置，
                    // 避免把低对比度窗口从屏幕中间拉到边缘。
                    if (a <= 1 && second_score == 0.0) || (b + 2 >= limit && first_score == 0.0) {
                        continue;
                    }
                    let score = first_score + second_score - delta.abs() as f32 * 0.002;
                    if score > best.0 {
                        best = (score, delta);
                    }
                }
                if best.0 - base < 0.04 { 0 } else { best.1 }
            };
            let dx = shift(0);
            let dy = shift(1);
            let mut moved = sides;
            moved[0] = (moved[0] as i32 + dx).clamp(0, self.aw as i32 - 1) as usize;
            moved[2] = (moved[2] as i32 + dx).clamp(0, self.aw as i32 - 1) as usize;
            moved[1] = (moved[1] as i32 + dy).clamp(0, self.ah as i32 - 1) as usize;
            moved[3] = (moved[3] as i32 + dy).clamp(0, self.ah as i32 - 1) as usize;
            let average = (0..4).map(|side| support(moved, side)).sum::<f32>() / 4.0;
            let back = |v: usize, full_dim: u32, analysis: usize| {
                (v as f32 / analysis as f32 * full_dim as f32).round() as i32
            };
            let cx = if dx == 0 {
                rect.x
            } else {
                back(moved[0], width, self.aw).clamp(0, (width as i32 - rect.width as i32).max(0))
            };
            let cy = if dy == 0 {
                rect.y
            } else {
                back(moved[1], height, self.ah)
                    .clamp(0, (height as i32 - rect.height as i32).max(0))
            };
            let (fx, fy) = refine_window_translation(
                self.image,
                rect,
                (cx, cy),
                window_seed.outer_pad,
                step_x,
                step_y,
            );
            // 宽高来自合成器，平移不应改变；贴边时由 clamp 截断。
            let snapped_inner = RectPx::new(fx, fy, rect.width, rect.height).clamp_to(full);
            if !window_seed.floating && rect.x > 0 && rect.right() < full.right() {
                tiled_anchor.get_or_insert((rect, snapped_inner));
            }
            inners.push((snapped_inner, layer(seeds, index)));
            let quality = if average >= 0.45 {
                0.92
            } else {
                0.5 + average * 0.4
            };
            window_candidates(&mut candidates, seeds, index, snapped_inner, full, quality);
        }
        (candidates, inners)
    }
}

#[allow(clippy::too_many_arguments)]
fn seed_support(
    gx: &[u8],
    gy: &[u8],
    aw: usize,
    ah: usize,
    sides: [usize; 4],
    threshold: u8,
    side: usize,
) -> f32 {
    let [left, top, right, bottom] = sides;
    // 屏幕边缘是真实截断面，没有可测量的梯度。
    let at_edge = match side {
        0 => left <= 1,
        1 => top <= 1,
        2 => right + 2 >= aw,
        _ => bottom + 2 >= ah,
    };
    if at_edge {
        return 0.85;
    }
    match side {
        0 => side_support_vertical(gx, aw, ah, left, top, bottom, threshold),
        1 => side_support(gy, aw, ah, top, left, right, threshold),
        2 => side_support_vertical(gx, aw, ah, right, top, bottom, threshold),
        _ => side_support(gy, aw, ah, bottom, left, right, threshold),
    }
}

fn candidate_rank(candidate: &Candidate) -> f32 {
    let area = u64::from(candidate.rect.width) * u64::from(candidate.rect.height);
    let tier = if candidate.seed || candidate.quality >= 0.72 {
        0.0
    } else {
        10_000.0
    };
    tier + (area as f32).sqrt().sqrt() / candidate.quality.max(0.1).powi(2)
}

fn line_scores(
    edges: &[u8],
    width: usize,
    height: usize,
    threshold: u8,
    horizontal: bool,
) -> Vec<f32> {
    let count = if horizontal { height } else { width };
    let span = if horizontal { width } else { height };
    let mut scores = vec![0.0; count];
    for (line, score) in scores.iter_mut().enumerate().take(count - 1).skip(1) {
        // 只统计允许 2 像素缺口的最长连续段：控件边框连续，文字行断续。
        let mut longest = 0usize;
        let mut run = 0usize;
        let mut gap = 0usize;
        for offset in 1..span - 1 {
            let index = if horizontal {
                line * width + offset
            } else {
                offset * width + line
            };
            if edges[index] >= threshold {
                run += 1 + gap;
                gap = 0;
                longest = longest.max(run);
            } else if run > 0 && gap < 2 {
                gap += 1;
            } else {
                run = 0;
                gap = 0;
            }
        }
        *score = longest as f32 / span as f32;
    }
    scores
}

fn local_lines(scores: &[f32], radius: usize, minimum: f32) -> Vec<Line> {
    let mut result: Vec<Line> = Vec::new();
    for position in radius..scores.len().saturating_sub(radius) {
        let score = scores[position];
        if score < minimum
            || (1..=radius)
                .any(|delta| scores[position - delta] > score || scores[position + delta] > score)
        {
            continue;
        }
        if let Some(last) = result.last_mut()
            && position.saturating_sub(last.position) <= radius * 2
        {
            if score > last.score {
                *last = Line { position, score };
            }
        } else {
            result.push(Line { position, score });
        }
    }
    result.sort_by(|a, b| b.score.total_cmp(&a.score));
    result
}

fn side_support(
    edges: &[u8],
    width: usize,
    height: usize,
    row: usize,
    left: usize,
    right: usize,
    threshold: u8,
) -> f32 {
    let start = left.min(width.saturating_sub(1));
    let end = right.min(width.saturating_sub(1)).max(start + 1);
    let step = ((end - start) / 24).max(1);
    let mut total = 0;
    let mut hit = 0;
    for y in row.saturating_sub(1)..=(row + 1).min(height - 1) {
        for x in (start..end).step_by(step) {
            total += 1;
            hit += usize::from(edges[y * width + x] >= threshold);
        }
    }
    hit as f32 / total.max(1) as f32
}
fn side_support_vertical(
    edges: &[u8],
    width: usize,
    height: usize,
    column: usize,
    top: usize,
    bottom: usize,
    threshold: u8,
) -> f32 {
    let start = top.min(height.saturating_sub(1));
    let end = bottom.min(height.saturating_sub(1)).max(start + 1);
    let step = ((end - start) / 24).max(1);
    let mut total = 0;
    let mut hit = 0;
    for y in (start..end).step_by(step) {
        for x in column.saturating_sub(1)..=(column + 1).min(width - 1) {
            total += 1;
            hit += usize::from(edges[y * width + x] >= threshold);
        }
    }
    hit as f32 / total.max(1) as f32
}

fn find(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        let next = parent[parent[x as usize] as usize];
        parent[x as usize] = next;
        x = next;
    }
    x
}

fn edge_jump(image: &ShmImage, p: i32, vertical: bool, from: i32, to: i32) -> f32 {
    let (w, h) = (image.width() as i32, image.height() as i32);
    let (limit, span_limit) = if vertical { (w, h) } else { (h, w) };
    if p <= 0 || p >= limit || to - from < 4 {
        return 0.0;
    }
    let margin = ((to - from) / 10).max(1);
    let start = (from + margin).max(0);
    let end = (to - margin).min(span_limit);
    if end <= start {
        return 0.0;
    }
    let step = ((end - start) / 48).max(1);
    let (mut sum, mut samples) = (0u32, 0u32);
    let mut along = start;
    while along < end {
        let (a, b) = if vertical {
            (
                image.rgba((p - 1) as u32, along as u32),
                image.rgba(p as u32, along as u32),
            )
        } else {
            (
                image.rgba(along as u32, (p - 1) as u32),
                image.rgba(along as u32, p as u32),
            )
        };
        sum += u32::from(
            a[0].abs_diff(b[0])
                .max(a[1].abs_diff(b[1]))
                .max(a[2].abs_diff(b[2])),
        );
        samples += 1;
        along += step;
    }
    sum as f32 / samples.max(1) as f32
}

fn pair_edge_score(first: f32, second: f32, at_start: bool, at_end: bool) -> f32 {
    match (at_start, at_end) {
        (true, true) => 0.0,
        (true, false) => second,
        (false, true) => first,
        (false, false) => 2.0 * first.min(second) + 0.1 * (first + second),
    }
}

fn refine_window_translation(
    image: &ShmImage,
    inner: RectPx,
    coarse: (i32, i32),
    outer_pad: [u32; 4],
    coarse_step_x: i32,
    coarse_step_y: i32,
) -> (i32, i32) {
    let (w, h) = (image.width() as i32, image.height() as i32);
    let (iw, ih) = (inner.width as i32, inner.height as i32);
    let [pl, pt, pr, pb] = outer_pad;
    let has_outer_x = pl > 0 || pr > 0;
    let has_outer_y = pt > 0 || pb > 0;
    let rx = coarse_step_x + pl.max(pr).min(24) as i32 + 6;
    let ry = coarse_step_y + pt.max(pb).min(24) as i32 + 6;

    let best_x = |y_ref: i32, cx: i32| -> i32 {
        let min_x = (cx - rx).max(0);
        let max_x = (cx + rx).min((w - iw).max(0));
        let score_at = |x: i32| -> f32 {
            let in_score = pair_edge_score(
                edge_jump(image, x, true, y_ref, y_ref + ih),
                edge_jump(image, x + iw, true, y_ref, y_ref + ih),
                x <= 0,
                x + iw >= w,
            );
            let out_score = if has_outer_x {
                let ox = x - pl as i32;
                let or = x + iw + pr as i32;
                let oy = (y_ref - pt as i32).max(0);
                let ob = (y_ref + ih + pb as i32).min(h);
                pair_edge_score(
                    edge_jump(image, ox, true, oy, ob),
                    edge_jump(image, or, true, oy, ob),
                    ox <= 0,
                    or >= w,
                )
            } else {
                0.0
            };
            in_score + out_score - (x - cx).abs() as f32 * 0.15
        };
        let base = score_at(cx);
        let mut best = (base, cx);
        for x in min_x..=max_x {
            let value = score_at(x);
            if value > best.0 {
                best = (value, x);
            }
        }
        if best.0 - base >= 4.0 { best.1 } else { cx }
    };

    let best_y = |x_ref: i32, cy: i32| -> i32 {
        let min_y = (cy - ry).max(0);
        let max_y = (cy + ry).min((h - ih).max(0));
        let score_at = |y: i32| -> f32 {
            let in_score = pair_edge_score(
                edge_jump(image, y, false, x_ref, x_ref + iw),
                edge_jump(image, y + ih, false, x_ref, x_ref + iw),
                y <= 0,
                y + ih >= h,
            );
            let out_score = if has_outer_y {
                let oy = y - pt as i32;
                let ob = y + ih + pb as i32;
                let ox = (x_ref - pl as i32).max(0);
                let or = (x_ref + iw + pr as i32).min(w);
                pair_edge_score(
                    edge_jump(image, oy, false, ox, or),
                    edge_jump(image, ob, false, ox, or),
                    oy <= 0,
                    ob >= h,
                )
            } else {
                0.0
            };
            in_score + out_score - (y - cy).abs() as f32 * 0.15
        };
        let base = score_at(cy);
        let mut best = (base, cy);
        for y in min_y..=max_y {
            let value = score_at(y);
            if value > best.0 {
                best = (value, y);
            }
        }
        if best.0 - base >= 4.0 { best.1 } else { cy }
    };

    let fx = best_x(coarse.1, coarse.0);
    let fy = best_y(fx, coarse.1);
    let fx = best_x(fy, fx);
    (fx, fy)
}

/// 在原分辨率上把每条边吸附到 ±radius 像素内最强的颜色跳变。
fn refine_regions(image: &ShmImage, regions: &mut [Candidate], radius: i32, bounds: RectPx) {
    let (w, h) = (image.width() as i32, image.height() as i32);
    // 表格相邻单元格共享边。缓存相同跨度的最终像素坐标，生命周期只覆盖本次分析网格。
    let mut edges = std::collections::HashMap::new();
    let mut best = |original: i32, vertical: bool, from: i32, to: i32| -> i32 {
        let limit = if vertical { w } else { h };
        if original <= radius {
            return 0;
        }
        if original >= limit - radius {
            return limit;
        }
        *edges
            .entry((original, vertical, from, to))
            .or_insert_with(|| {
                let mut choice = (edge_jump(image, original, vertical, from, to), original);
                for p in original - radius..=original + radius {
                    if p == original {
                        continue;
                    }
                    let value =
                        edge_jump(image, p, vertical, from, to) - (p - original).abs() as f32 * 0.5;
                    if value > choice.0 {
                        choice = (value, p);
                    }
                }
                if choice.0 >= 6.0 { choice.1 } else { original }
            })
    };
    for candidate in regions {
        let rect = candidate.rect;
        let left = best(rect.x, true, rect.y, rect.bottom());
        let right = best(rect.right(), true, rect.y, rect.bottom());
        let top = best(rect.y, false, left, right);
        let bottom = best(rect.bottom(), false, left, right);
        if right - left < 4 || bottom - top < 4 {
            continue;
        }
        candidate.rect =
            RectPx::new(left, top, (right - left) as u32, (bottom - top) as u32).clamp_to(bounds);
    }
}

fn deduplicate(candidates: &mut Vec<Candidate>) {
    let mut result: Vec<Candidate> = Vec::with_capacity(candidates.len());
    for candidate in candidates.drain(..) {
        if let Some(existing) = result.iter_mut().find(|other| {
            other.layer == candidate.layer
                && !(other.seed && candidate.seed && other.rect != candidate.rect)
                && iou(candidate.rect, other.rect) > 0.92
        }) {
            // 合成器给的窗口尺寸比图像证据更可靠：与种子重叠时保留种子矩形，
            // 只合并质量、种子和焦点标记；同一窗口的不同边界层（含边框/纯内容）同时保留。
            let existing_seed = existing.seed;
            existing.seed |= candidate.seed;
            existing.primary |= candidate.primary;
            if existing_seed && !candidate.seed {
                existing.quality = existing.quality.max(candidate.quality);
            } else if candidate.seed && !existing_seed {
                existing.rect = candidate.rect;
                existing.quality = existing.quality.max(candidate.quality);
            } else if candidate.quality > existing.quality {
                existing.rect = candidate.rect;
                existing.quality = candidate.quality;
            }
        } else {
            result.push(candidate);
        }
    }
    *candidates = result;
}
fn iou(a: RectPx, b: RectPx) -> f32 {
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let right = a.right().min(b.right());
    let bottom = a.bottom().min(b.bottom());
    if right <= left || bottom <= top {
        return 0.0;
    }
    let intersection = (right - left) as f32 * (bottom - top) as f32;
    let union = (a.width * a.height + b.width * b.height) as f32 - intersection;
    intersection / union.max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::{PixelSize, RgbaPixels};

    fn candidate(rect: RectPx, seed: bool) -> Candidate {
        Candidate {
            rect,
            quality: 0.9,
            seed,
            primary: false,
            layer: 0,
        }
    }

    fn image_from(width: u32, height: u32, pixel: impl Fn(u32, u32) -> u8) -> ShmImage {
        let mut bytes = vec![0u8; (width * height * 4) as usize];
        for y in 0..height {
            for x in 0..width {
                let v = pixel(x, y);
                let i = ((y * width + x) * 4) as usize;
                bytes[i..i + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        ShmImage::from_rgba(
            &RgbaPixels::from_rgba(PixelSize::new(width, height).unwrap(), bytes).unwrap(),
        )
        .unwrap()
    }

    fn close(rect: RectPx, expected: RectPx, tolerance: i32) -> bool {
        (rect.x - expected.x).abs() <= tolerance
            && (rect.y - expected.y).abs() <= tolerance
            && (rect.right() - expected.right()).abs() <= tolerance
            && (rect.bottom() - expected.bottom()).abs() <= tolerance
    }

    #[test]
    fn crowded_candidates_keep_both_borders_and_distant_controls() {
        let bounds = RectPx::new(100, 200, 1000, 1000);
        let outer = RectPx::new(102, 202, 995, 995);
        let inner = RectPx::new(104, 204, 991, 991);
        let far = RectPx::new(900, 1000, 60, 60);
        let mut items: Vec<_> = (1..=100)
            .map(|i| candidate(RectPx::new(110, 210, i, i), false))
            .collect();
        items.push(candidate(far, false));
        items.push(candidate(inner, true));
        items.push(Candidate {
            primary: true,
            ..candidate(outer, true)
        });
        deduplicate(&mut items);
        limit_candidates(&mut items, bounds, 4);
        assert_eq!(items.len(), 4);
        assert!(items.iter().any(|c| c.primary && c.rect == outer));
        let point = (920., 1020.);
        assert_eq!(at(&items, point, bounds), far);
        assert_eq!(step(&items, point, far, bounds, 1), inner);
        assert_eq!(step(&items, point, inner, bounds, 1), outer);
    }

    #[test]
    fn low_contrast_windows_remain_selectable() {
        let image = image_from(512, 300, |_, _| 80);
        let windows = [
            RectPx::new(40, 40, 140, 180),
            RectPx::new(260, 40, 140, 180),
        ];
        let items = detect(&image, &windows);
        for (i, window) in windows.iter().enumerate() {
            assert!(
                items
                    .iter()
                    .any(|c| c.seed && c.rect == *window && c.primary == (i == 0))
            );
        }
    }

    #[test]
    fn dense_4k_grid_keeps_all_four_windows_and_cells() {
        let mut image = ShmImage::new(3840, 2160, 3840 * 4).unwrap();
        for (y, row) in image.bytes_mut().chunks_exact_mut(3840 * 4).enumerate() {
            for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
                let v = if x % 120 < 6 || y % 72 < 6 {
                    30
                } else {
                    210 + (y / 72 % 30) as u8
                };
                pixel.copy_from_slice(&[v, v, v, 255]);
            }
        }
        let windows = [0, 1, 2, 3].map(|i| RectPx::new(i * 960 + 6, 6, 948, 2148));
        let start = std::time::Instant::now();
        let items = detect(&image, &windows);
        eprintln!("4K grid detection: {:?}", start.elapsed());
        assert_eq!(items.len(), MAX_CANDIDATES);
        assert_eq!(items.iter().filter(|c| c.seed).count(), windows.len());
        assert_eq!(items.iter().filter(|c| c.primary).count(), 1);
        let bounds = RectPx::new(0, 0, 3840, 2160);
        for (i, window) in windows.iter().enumerate() {
            let point = ((window.x + 154) as f32, 90.);
            let hit = at(&items, point, bounds);
            assert!(
                close(hit, RectPx::new(window.x + 120, 78, 114, 66), 2),
                "{hit:?}"
            );
            let seed = items
                .iter()
                .find(|c| c.seed && contains_rect(c.rect, hit))
                .unwrap();
            assert_eq!(seed.primary, i == 0);
            assert_eq!(
                (seed.rect.width, seed.rect.height),
                (window.width, window.height)
            );
        }
    }

    #[test]
    fn wheel_backtracks_through_crossing_panels_without_stopping_on_weak_strips() {
        let screen = RectPx::new(0, 0, 1000, 900);
        let window = RectPx::new(50, 50, 900, 800);
        let card = RectPx::new(120, 200, 200, 100);
        let strip = RectPx::new(75, 200, 360, 110);
        let column = RectPx::new(210, 80, 350, 650);
        let mut weak = candidate(strip, false);
        weak.quality = 0.56;
        let items = [
            candidate(window, true),
            weak,
            candidate(card, false),
            candidate(column, false),
        ];
        let mut cursor = Cursor::default();
        let p = (235., 246.);
        assert_eq!(cursor.hover(&items, p, screen, screen), card);
        assert_eq!(cursor.step(&items, p, card, screen, 1), window);
        assert_eq!(cursor.step(&items, (236., 245.), window, screen, -1), card);
        assert_eq!(cursor.step(&items, p, card, screen, -1), card);
        // A different point must not reuse the previous path.
        assert_eq!(
            cursor.step(&items, (510., 400.), window, screen, -1),
            column
        );
    }

    #[test]
    fn hover_dead_zone_is_scaled_but_does_not_accumulate() {
        let screen = RectPx::new(0, 0, 600, 200);
        let a = RectPx::new(0, 0, 300, 200);
        let b = RectPx::new(300, 0, 300, 200);
        let items = [candidate(a, true), candidate(b, true)];
        let mut cursor = Cursor::default();
        let hover = |c: &mut Cursor, x, r| c.hover_scaled(&items, (x, 100.), r, screen, 1.5);
        assert_eq!(hover(&mut cursor, 299., screen), a);
        assert_eq!(hover(&mut cursor, 300., a), a);
        assert_eq!(hover(&mut cursor, 302., a), a);
        assert_eq!(hover(&mut cursor, 303., a), b);
        assert_eq!(cursor.step(&items, (303., 100.), b, screen, 1), screen);
        assert_eq!(hover(&mut cursor, 335., screen), screen);
        assert_eq!(hover(&mut cursor, 341., screen), b);
    }

    #[test]
    fn exact_window_does_not_follow_a_stronger_edge() {
        let image = image_from(640, 400, |x, y| {
            if (212..412).contains(&x) && (105..245).contains(&y) {
                200
            } else {
                30
            }
        });
        let rect = RectPx::new(140, 105, 200, 140);
        let seed = WindowSeed {
            exact_position: true,
            ..WindowSeed::plain(rect)
        };
        let items = detect_windows(&image, &[seed]);
        assert_eq!(items.iter().find(|c| c.primary).unwrap().rect, rect);
    }

    #[test]
    fn hover_prefers_inner_region_and_wheel_walks_the_hierarchy() {
        let bounds = RectPx::new(0, 0, 200, 140);
        let outer = RectPx::new(10, 10, 180, 120);
        let inner = RectPx::new(50, 40, 80, 50);
        let candidates = vec![candidate(outer, true), candidate(inner, false)];
        assert_eq!(at(&candidates, (60.0, 50.0), bounds), inner);
        assert_eq!(step(&candidates, (60.0, 50.0), inner, bounds, 1), outer);
        assert_eq!(step(&candidates, (60.0, 50.0), outer, bounds, 1), bounds);
        assert_eq!(step(&candidates, (60.0, 50.0), bounds, bounds, -1), outer);
        assert_eq!(step(&candidates, (60.0, 50.0), outer, bounds, -1), inner);
        let mut cursor = Cursor::default();
        assert_eq!(
            cursor.step(&candidates, (60.0, 50.0), inner, bounds, 1),
            outer
        );
        // 小幅移动保持滚轮选定的层级。
        assert_eq!(
            cursor.hover(&candidates, (64.0, 52.0), outer, bounds),
            outer
        );
    }

    #[test]
    fn detects_panels_and_snaps_estimated_window_seeds() {
        let (w, h) = (640u32, 400u32);
        let image = image_from(w, h, |x, y| {
            if (120..520).contains(&x) && (80..330).contains(&y) {
                235
            } else {
                40
            }
        });
        // 估算的窗口位置偏了 14 像素。
        let seed = RectPx::new(134, 66, 400, 250);
        let candidates = detect(&image, &[seed]);
        let snapped = candidates.iter().find(|c| c.seed).expect("seed kept");
        for (a, b) in [
            (snapped.rect.x, 120),
            (snapped.rect.y, 80),
            (snapped.rect.right(), 520),
            (snapped.rect.bottom(), 330),
        ] {
            assert!((a - b).abs() <= 3, "{:?}", snapped.rect);
        }
        assert!(!candidates.is_empty());
        assert!(candidates.iter().any(|c| c.primary));
    }

    #[test]
    fn primary_seed_is_located_without_placement_assumptions() {
        // niri 的顶栏高度/居中模式/列间距都可能与重建假设不同，焦点窗口必须能在
        // 整屏范围找到真实位置，而不是只在估算位置附近吸附。
        let (w, h) = (1600u32, 1000u32);
        let window = RectPx::new(300, 420, 500, 300);
        let image = image_from(w, h, |x, y| {
            let (x, y) = (x as i32, y as i32);
            if x >= window.x && x < window.right() && y >= window.y && y < window.bottom() {
                200
            } else {
                30
            }
        });
        // 估算位置垂直偏了 150 像素，超过局部吸附半径。
        let seed = RectPx::new(300, 270, 500, 300);
        let candidates = detect(&image, &[seed]);
        let primary = candidates
            .iter()
            .find(|candidate| candidate.primary)
            .expect("primary seed");
        assert!(close(primary.rect, window, 4), "{:?}", primary.rect);
    }

    #[test]
    fn window_analysis_finds_small_controls_and_bands() {
        let (w, h) = (1600u32, 1000u32);
        let window = RectPx::new(400, 150, 800, 700);
        let panel = RectPx::new(700, 300, 44, 18);
        let row = RectPx::new(400, 600, 800, 36);
        let image = image_from(w, h, |x, y| {
            let (x, y) = (x as i32, y as i32);
            if x >= panel.x && x < panel.right() && y >= panel.y && y < panel.bottom() {
                230
            } else if x >= row.x && x < row.right() && y >= row.y && y < row.bottom() {
                90
            } else if x >= window.x && x < window.right() && y >= window.y && y < window.bottom() {
                45
            } else {
                24
            }
        });
        let candidates = detect(&image, &[window]);
        // 44x18 的面板在整屏 800px 分析里只剩 22x9，窗口内分析才能保留。
        assert!(
            candidates
                .iter()
                .any(|candidate| close(candidate.rect, panel, 4)),
            "small panel missing: {:#?}",
            candidates
                .iter()
                .filter(|c| close(c.rect, panel, 24))
                .collect::<Vec<_>>()
        );
        // 单条分隔线切出的整宽列表行由 bands 生成。
        assert!(
            candidates.iter().any(|candidate| {
                close(candidate.rect, row, 6)
                    || (candidate.rect.y <= row.y + 4
                        && candidate.rect.bottom() >= row.bottom() - 4
                        && candidate.rect.height <= row.height * 2)
            }),
            "row band missing"
        );
    }

    #[test]
    fn embedded_picture_does_not_split_into_text_blocks() {
        // 在白色卡片里放入一幅带有三行重复纹理的深色图。
        let image = image_from(600, 400, |x, y| {
            if (80..520).contains(&x) && (115..335).contains(&y) {
                if (160..300).contains(&x) && (160..220).contains(&y) && x % 7 < 3 && y % 20 < 12 {
                    180
                } else {
                    30
                }
            } else if (48..552).contains(&x) && (40..360).contains(&y) {
                245
            } else {
                205
            }
        });
        let full = RectPx::new(0, 0, 600, 400);
        let grid = Grid::new(&image, full, WINDOW);
        let mut raw = Vec::new();
        grid.add_text_blocks(&mut raw, &[]);
        assert!(!raw.is_empty(), "样本应能触发文字分组");
        let regions = grid.refined_regions(MAX_CANDIDATES, true);
        assert_eq!(
            at(&regions, (206., 185.), full),
            RectPx::new(80, 115, 440, 220)
        );
    }

    #[test]
    fn clipped_columns_stay_at_the_screen_edges_and_follow_the_focused_row() {
        let image = image_from(960, 540, |x, y| {
            if (200..760).contains(&x) && (30..510).contains(&y) {
                210
            } else if y < 12 || (x < 200 && x > 16 && y < 492) {
                150
            } else {
                25
            }
        });
        let seeds = [
            RectPx::new(200, 28, 560, 480),
            RectPx::new(0, 28, 184, 480),
            RectPx::new(776, 28, 184, 480),
        ]
        .map(WindowSeed::plain);
        let items = detect_windows(&image, &seeds);
        for x in [0, 776] {
            assert!(
                items
                    .iter()
                    .any(|c| c.seed && c.rect == RectPx::new(x, 30, 184, 480))
            );
        }
    }

    #[test]
    fn niri_focus_ring_snaps_to_exact_pixel_and_supports_both_border_preferences() {
        let (w, h) = (2560u32, 1440u32);
        let bounds = RectPx::new(0, 0, w, h);
        let true_inner = RectPx::new(443, 64, 1673, 1358);
        let true_outer = RectPx::new(438, 59, 1683, 1368);
        let mut bytes = vec![0u8; (w * h * 4) as usize];
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let rgb = if x >= true_inner.x
                    && x < true_inner.right()
                    && y >= true_inner.y
                    && y < true_inner.bottom()
                {
                    [0, 0, 0, 255]
                } else if x >= true_outer.x
                    && x < true_outer.right()
                    && y >= true_outer.y
                    && y < true_outer.bottom()
                {
                    [245, 184, 175, 255]
                } else {
                    [253, 253, 253, 255]
                };
                let i = ((y as u32 * w + x as u32) * 4) as usize;
                bytes[i..i + 4].copy_from_slice(&rgb);
            }
        }
        let image = ShmImage::from_rgba(
            &RgbaPixels::from_rgba(PixelSize::new(w, h).unwrap(), bytes).unwrap(),
        )
        .unwrap();

        // 模拟重建位置偏了 (-2, -3) 像素（正是此前导致上/左半截边框、下/右裁边的问题）。
        let estimated_inner = RectPx::new(441, 61, 1673, 1358);
        let with_border_seed = WindowSeed {
            preferred: WindowSeed::outer_for(estimated_inner, [5, 5, 5, 5], bounds),
            inner: estimated_inner,
            outer_pad: [5, 5, 5, 5],
            prefer_outer: true,
            ..WindowSeed::plain(estimated_inner)
        };
        let candidates = detect_windows(&image, &[with_border_seed]);
        let primary = candidates.iter().find(|c| c.primary).expect("primary");
        assert_eq!(primary.rect, true_outer);
        assert!(candidates.iter().any(|c| c.seed && c.rect == true_inner));
        assert_eq!(
            step(&candidates, (1200.0, 700.0), true_outer, bounds, -1),
            true_inner
        );
        assert_eq!(
            step(&candidates, (1200.0, 700.0), true_inner, bounds, 1),
            true_outer
        );

        let content_only_seed = WindowSeed {
            preferred: estimated_inner,
            inner: estimated_inner,
            outer_pad: [5, 5, 5, 5],
            prefer_outer: false,
            ..WindowSeed::plain(estimated_inner)
        };
        let candidates = detect_windows(&image, &[content_only_seed]);
        let primary = candidates.iter().find(|c| c.primary).expect("primary");
        assert_eq!(primary.rect, true_inner);
        assert!(candidates.iter().any(|c| c.seed && c.rect == true_outer));
        assert_eq!(
            at(&candidates, (1200.0, 700.0), bounds),
            true_inner,
            "hovering empty window should prefer pure content when include_border = false"
        );
    }
}
