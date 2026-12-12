//! 固定的 niri 浮窗样本和合成密集表格。无需连接桌面或读取用户配置。
use babry::{
    compositor::WindowSeed,
    core::RectPx,
    shm_image::ShmImage,
    smart_select::{self, Candidate},
};
use std::{hint::black_box, time::Instant};

fn dialog() -> (ShmImage, Vec<WindowSeed>) {
    let img = ShmImage::read_png_bytes(include_bytes!("fixtures/niri-dialog.png")).unwrap();
    let mut front = WindowSeed::plain(RectPx::new(642, 360, 636, 360));
    front.exact_position = true;
    front.floating = true;
    front.outer_pad = [4; 4];
    front.prefer_outer = true;
    front.preferred = RectPx::new(638, 356, 644, 368);
    (
        img,
        vec![front, WindowSeed::plain(RectPx::new(16, 16, 897, 1048))],
    )
}
fn dialog_hits(candidates: &[Candidate]) -> (usize, usize) {
    // 两个按钮、左侧导航、文件夹图标、开关。按左/中/右三处分别测量。
    let targets = [
        RectPx::new(666, 652, 288, 44),
        RectPx::new(966, 652, 288, 44),
        RectPx::new(24, 122, 131, 32),
        RectPx::new(197, 153, 30, 30),
        RectPx::new(788, 282, 44, 22),
    ];
    let mut hits = 0;
    for rect in targets {
        for n in [1, 5, 9] {
            let p = (
                rect.x as f32 + rect.width as f32 * n as f32 / 10.,
                rect.y as f32 + rect.height as f32 / 2.,
            );
            let hit = smart_select::at(candidates, p, RectPx::new(0, 0, 1920, 1080));
            if [
                hit.x - rect.x,
                hit.y - rect.y,
                hit.right() - rect.right(),
                hit.bottom() - rect.bottom(),
            ]
            .iter()
            .all(|d| d.abs() <= 1)
            {
                hits += 1;
            } else {
                eprintln!("{p:?}: expected {rect:?}, got {hit:?}");
            }
        }
    }
    (hits, targets.len() * 3)
}

fn grid(width: u32, height: u32) -> (ShmImage, Vec<WindowSeed>) {
    let mut image = ShmImage::new(width, height, width * 4).unwrap();
    for (y, row) in image
        .bytes_mut()
        .chunks_exact_mut(width as usize * 4)
        .enumerate()
    {
        for (x, pixel) in row.chunks_exact_mut(4).enumerate() {
            let v = if x % 120 < 6 || y % 72 < 6 {
                30
            } else {
                210 + (y / 72 % 30) as u8
            };
            pixel.copy_from_slice(&[v, v, v, 255]);
        }
    }
    let windows = (0..4)
        .map(|i| {
            WindowSeed::plain(RectPx::new(
                (i * width / 4 + 6) as i32,
                6,
                width / 4 - 12,
                height - 12,
            ))
        })
        .collect();
    (image, windows)
}

#[test]
fn foreground_controls_are_not_clipped_to_the_background_window() {
    let (image, seeds) = dialog();
    let items = smart_select::detect_windows(&image, &seeds);
    let (hits, total) = dialog_hits(&items);
    assert_eq!(hits, total);
    let bounds = RectPx::new(0, 0, 1920, 1080);
    let point = (810., 674.);
    let button = RectPx::new(666, 652, 288, 44);
    let mut cursor = smart_select::Cursor::default();
    let mut rect = button;
    // 允许有中间面板，但浮窗内部不能跳到错位的下层窗口。
    let mut path = vec![button];
    while rect != bounds {
        let next = cursor.step(&items, point, rect, bounds, 1);
        assert!(next != rect);
        assert!(next == bounds || next.clamp_to(seeds[0].preferred) == next);
        path.push(next);
        rect = next;
    }
    assert!(path.contains(&seeds[0].preferred));
    assert!(path.contains(&seeds[0].inner));
    for expected in path.iter().rev().skip(1) {
        rect = cursor.step(&items, point, rect, bounds, -1);
        assert_eq!(rect, *expected);
    }
}

#[test]
#[ignore = "manual performance baseline, run with --ignored --nocapture"]
fn selection_timings() {
    for (name, (image, seeds)) in [
        ("dialog", dialog()),
        ("1440p", grid(2560, 1440)),
        ("2160p", grid(3840, 2160)),
    ] {
        let items = smart_select::detect_windows(&image, &seeds);
        if name == "dialog" {
            println!("dialog points: {:?}", dialog_hits(&items));
        }
        let mut times = Vec::new();
        for _ in 0..9 {
            let start = Instant::now();
            black_box(smart_select::detect_windows(&image, &seeds));
            times.push(start.elapsed());
        }
        times.sort();
        let bounds = RectPx::new(0, 0, image.width(), image.height());
        let start = Instant::now();
        for i in 0..10000u32 {
            let point = (
                ((i * 59) % image.width()) as f32,
                ((i * 37) % image.height()) as f32,
            );
            black_box(smart_select::at(&items, point, bounds));
        }
        println!(
            "{name} n={} median={:?} max={:?} mean_lookup={:?}",
            items.len(),
            times[4],
            times[8],
            start.elapsed() / 10000
        );
    }
}

// 样本来自独立的 Ghostty 测试命令和本地 Chrome 测试网页，没有用户桌面内容。
// 既验证占满输出的窗口，也验证整屏和局部候选合并后的命中顺序。
fn replay_content(png: &[u8], check: impl Fn(&[Candidate], RectPx)) {
    let mut src = ShmImage::read_png_bytes(png).unwrap();
    let (w, h) = (src.width(), src.height());
    let win = RectPx::new(0, 0, w, h);
    for margin in [0, 80] {
        let mut frame = ShmImage::new(w + margin, h + margin, (w + margin) * 4).unwrap();
        for (input, output) in src.bytes_mut().chunks_exact(w as usize * 4).zip(
            frame
                .bytes_mut()
                .chunks_exact_mut((w + margin) as usize * 4),
        ) {
            output[..input.len()].copy_from_slice(input);
        }
        let seed = WindowSeed {
            exact_position: true,
            ..WindowSeed::plain(win)
        };
        let items = smart_select::detect_windows(&frame, &[seed]);
        check(&items, RectPx::new(0, 0, w + margin, h + margin));
    }
}

#[test]
fn ghostty_keeps_indented_lines_and_separates_commands() {
    replay_content(
        include_bytes!("fixtures/ghostty-blocks.png"),
        |items, bounds| {
            for (y, top, bottom, right) in [
                (85., 32, 270, 738),
                (443., 320, 524, 752),
                (610., 574, 668, 800),
            ] {
                let r = smart_select::at(items, (185., y), bounds);
                assert!(
                    (2..=20).contains(&r.x) && (right..=right + 30).contains(&r.right()),
                    "{r:?}"
                );
                assert!(
                    (top - 16..=top).contains(&r.y) && (bottom..=bottom + 20).contains(&r.bottom()),
                    "{r:?}"
                );
                assert_eq!(smart_select::at(items, ((right - 9) as f32, y), bounds), r);
            }
            for y in [295., 549., 730.] {
                assert_eq!(
                    smart_select::at(items, (100., y), bounds),
                    RectPx::new(0, 0, 1625, 1287)
                );
            }
        },
    );
}

#[test]
fn chrome_preserves_code_images_paragraphs_and_table_hierarchy() {
    replay_content(
        include_bytes!("fixtures/chrome-cards.png"),
        |items, bounds| {
            let walk = |p, expected: &[RectPx]| {
                let mut cursor = smart_select::Cursor::default();
                let mut r = smart_select::at(items, p, bounds);
                assert_eq!(r, expected[0]);
                for &parent in &expected[1..] {
                    r = cursor.step(items, p, r, bounds, 1);
                    assert_eq!(r, parent);
                }
                for &child in expected.iter().rev().skip(1) {
                    r = cursor.step(items, p, r, bounds, -1);
                    assert_eq!(r, child);
                }
            };
            walk(
                (139., 170.),
                &[
                    RectPx::new(66, 114, 532, 132),
                    RectPx::new(42, 42, 580, 350),
                ],
            );
            walk(
                (131., 602.),
                &[
                    RectPx::new(66, 494, 532, 228),
                    RectPx::new(42, 422, 580, 350),
                ],
            );
            walk(
                (731., 177.),
                &[
                    RectPx::new(676, 162, 145, 49),
                    RectPx::new(676, 162, 402, 49),
                    RectPx::new(676, 114, 402, 193),
                    RectPx::new(652, 42, 450, 350),
                ],
            );
            for (y, top) in [(519., 500), (650., 618)] {
                let r = smart_select::at(items, (808., y), bounds);
                assert!(
                    r.y.abs_diff(top) < 12
                        && (65..=91).contains(&r.height)
                        && (240..=295).contains(&r.width),
                    "{r:?}"
                );
            }
        },
    );
}
