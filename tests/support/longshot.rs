/// 浏览器长页面：顶部是吸顶标题栏，下面每一行右侧是按序号编码颜色的色块。
/// 序号 i 编码为 (20 + i%12·20, 20 + (i/12)%12·20, 20 + (i/144)·20)，按列解码即可
/// 检查拼接结果是否连续、没有重复或缺行。
const LONGSHOT_ROWS: u32 = 260;
const LONGSHOT_ROW_CSS: f64 = 44.0;
const LONGSHOT_HEADER: [u8; 3] = [5, 250, 5];

fn longshot_page() -> String {
    let mut rows = String::new();
    for i in 0..LONGSHOT_ROWS {
        let (r, g, b) = (20 + i % 12 * 20, 20 + i / 12 % 12 * 20, 20 + i / 144 * 20);
        rows.push_str(&format!(
            "<div class=r style=\"background:rgb({r},{g},{b})\"><span>第 {i} 行 Babry 长截图 {}</span></div>\n",
            "测试文本 ".repeat((i % 5 + 1) as usize)
        ));
    }
    format!(
        "<!doctype html><meta charset=utf-8><style>\
         html,body{{margin:0;font:15px sans-serif;background:#fff}}\
         header{{position:sticky;top:0;height:56px;background:rgb(5,250,5);font:20px sans-serif;padding:14px}}\
         .r{{height:{LONGSHOT_ROW_CSS}px;display:flex;align-items:center}}\
         .r span{{width:45%;height:100%;background:#fff;display:flex;align-items:center;padding-left:10px}}\
         </style><header>Babry 长截图吸顶标题</header>\n{rows}"
    )
}

fn decode_row(p: [u8; 4]) -> Option<u32> {
    let digit = |c: u8, max: u32| {
        let value = (f64::from(c) - 20.0) / 20.0;
        let rounded = value.round();
        ((value - rounded).abs() * 20.0 <= 6.0 && rounded >= 0.0 && rounded < f64::from(max))
            .then_some(rounded as u32)
    };
    Some(digit(p[0], 12)? + digit(p[1], 12)? * 12 + digit(p[2], 3)? * 144)
}

#[test]
#[ignore = "needs a live Wayland session with google-chrome; scrolls a browser window"]
fn longshot_scrolls_and_stitches_browser_page() {
    longshot_browser(LongshotCase::Annotate);
}

#[test]
#[ignore = "needs a live Wayland session with google-chrome and space for the preview"]
fn longshot_trims_browser_page() {
    longshot_browser(LongshotCase::TrimCanvas);
}

#[test]
#[ignore = "needs a live Wayland session with google-chrome and space for the preview"]
fn longshot_trims_while_scrolling() {
    longshot_browser(LongshotCase::TrimLive);
}

#[test]
#[ignore = "needs a Wayland session with Chrome; rapid scrolling with an animated sticky header"]
fn longshot_matches_rapid_scroll_with_dynamic_header() {
    longshot_browser(LongshotCase::Rapid);
}

#[test]
#[ignore = "needs a Wayland session with Chrome; deliberately jumps beyond a viewport"]
fn longshot_reports_a_real_gap_then_recovers() {
    longshot_browser(LongshotCase::Recover);
}

#[derive(PartialEq)]
enum LongshotCase {
    Recover,
    Rapid,
    Annotate,
    TrimLive,
    TrimCanvas,
}

fn longshot_browser(case: LongshotCase) {
    let backend = Backend::detect().unwrap();
    let chrome = ["google-chrome-stable", "google-chrome", "chromium"]
        .into_iter()
        .find(|name| {
            Command::new("which")
                .arg(name)
                .output()
                .is_ok_and(|o| o.status.success())
        });
    let Some(chrome) = chrome else {
        eprintln!("skip: 没有 Chrome/Chromium");
        return;
    };
    let (_temp, dir) = directory(match case {
        LongshotCase::Annotate => "longshot",
        LongshotCase::TrimLive => "live-trim",
        LongshotCase::Rapid => "rapid",
        LongshotCase::Recover => "recover",
        LongshotCase::TrimCanvas => "trim",
    });
    let page = dir.join("page.html");
    let mut html = longshot_page();
    if case == LongshotCase::Rapid {
        // 吸顶栏右侧的动态指示器会使逐字节比较固定栏失效。
        html.push_str(
            r#"<style>
            header::after {content:"";position:absolute;right:12%;top:0;width:32px;height:100%;
                animation:heartbeat 410ms linear alternate infinite}
            @keyframes heartbeat { from {background:#000} to {background:#fff} }
        </style>"#,
        );
    }
    if case == LongshotCase::Recover {
        // 让第一格滚轮跳过两屏。回滚到起点后恢复浏览器的默认行为。
        html.push_str(
            r#"<script>
            let jumps = 0;
            window.addEventListener("wheel", e => {
                if (jumps >= 2) return;
                e.preventDefault();
                window.scrollTo(0, jumps++ == 0 ? window.innerHeight * 2 : 0);
            }, {passive: false});
        </script>"#,
        );
    }
    std::fs::write(&page, html).unwrap();
    let mut browser = Command::new(chrome)
        .arg(format!("--user-data-dir={}", dir.join("chrome").display()))
        .args([
            "--ozone-platform=wayland",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
        ])
        .arg(format!("--app=file://{}", page.display()))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    struct Kill(Child);
    impl Drop for Kill {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    pause(4000);
    assert!(browser.try_wait().unwrap().is_none(), "浏览器启动失败");
    let browser = Kill(browser);
    // 测试期间切换工作区时，不能把后续滚轮和点击发送给其他窗口。
    let check_browser = || {
        if backend != Backend::Niri {
            return;
        }
        let query = Command::new("niri")
            .args(["msg", "-j", "focused-window"])
            .output()
            .unwrap();
        let active: serde_json::Value = serde_json::from_slice(&query.stdout).unwrap();
        assert_eq!(
            active["pid"].as_u64(),
            Some(u64::from(browser.0.id())),
            "测试浏览器失去焦点，停止输入"
        );
    };
    check_browser();

    let output = compositor::select_output(&compositor::outputs().unwrap(), None).unwrap();
    let screen = (output.width, output.height);
    let before = capture(&output.name);
    let scale = f64::from(before.width()) / f64::from(output.width);
    // niri 给出焦点窗口；其他合成器取屏幕中央一块区域，由测试者把浏览器放在那里。
    let window = (backend == Backend::Niri)
        .then(|| compositor::window_regions(&output, (before.width(), before.height())))
        .and_then(|seeds| seeds.first().copied())
        .map(|r| {
            (
                f64::from(r.x) / scale,
                f64::from(r.y) / scale,
                f64::from(r.right()) / scale,
                f64::from(r.bottom()) / scale,
            )
        })
        .unwrap_or((
            f64::from(output.width) * 0.25,
            f64::from(output.height) * 0.1,
            f64::from(output.width) * 0.75,
            f64::from(output.height) * 0.85,
        ));
    // 避开浏览器标题栏和窗口边框，但把吸顶标题栏留在选区里。
    let (left, top, right, bottom) = (
        (window.0 + 30.).round(),
        (window.1 + 50.).round(),
        (window.2 - 40.).round(),
        (window.3 - 60.).min(f64::from(screen.1) - 80.).round(),
    );
    println!("浏览器窗口 {window:?}，选区 ({left}, {top})-({right}, {bottom})");

    let input = Input::new(screen);
    let mut editor = Editor::start(&dir, false);
    input.drag((left, top), (right, bottom), 50);
    pause(200);
    let selection = native_ui::BoxF {
        x: left as f32,
        y: top as f32,
        width: (right - left) as f32,
        height: (bottom - top) as f32,
    };
    let ui = native_ui::EditorUi {
        editing: true,
        ocr_enabled: babry::config::resolve_ocr_config().unwrap().is_available(),
        ..Default::default()
    };
    let toolbar = ui.toolbar(screen, selection);
    let click_tool = |ui: &native_ui::EditorUi, action| {
        let bar = ui.toolbar(screen, selection);
        let p = (0..bar.width as u32)
            .map(|dx| (f64::from(bar.x) + f64::from(dx), f64::from(bar.y) + 25.))
            .find(|&p| ui.hit(screen, selection, p) == Some(action))
            .expect("工具栏按钮");
        input.click(p.0 + 10., p.1);
    };
    click_tool(&ui, native_ui::Action::Longshot);
    pause(900);
    check_browser();
    let overlay = screenshot(&output.name, &dir.join("overlay.png"));
    let region = RectPx::new(
        left as i32,
        top as i32,
        (right - left) as u32,
        (bottom - top) as u32,
    );
    // 滚轮逐格向下，每格之间给浏览器平滑滚动和取帧留时间。工具栏全程可见。
    input.move_to((left + right) / 2., (top + bottom) / 2.);
    if case == LongshotCase::Recover {
        input.scroll(1);
        pause(900);
        screenshot(&output.name, &dir.join("gap.png"));
        input.scroll(-1);
        pause(500);
        screenshot(&output.name, &dir.join("recovered.png"));
    }
    if matches!(case, LongshotCase::Rapid | LongshotCase::Recover) {
        for (steps, ms) in [(4, 165), (12, 48), (12, 24)] {
            for _ in 0..steps {
                input.scroll(1);
                pause(ms);
            }
            pause(320);
        }
    } else {
        for _ in 0..28 {
            input.scroll(1);
            pause(160);
        }
    }
    pause(800);
    check_browser();
    screenshot(&output.name, &dir.join("scrolled.png"));
    let live_range = (case == LongshotCase::TrimLive).then(|| {
        let log = std::fs::read_to_string(dir.join("editor.log")).unwrap();
        let height: u32 = log
            .lines()
            .rev()
            .find_map(|line| {
                line.strip_prefix("babry: 长截图 ")?
                    .split_once(" 高度 ")?
                    .1
                    .split_whitespace()
                    .next()?
                    .parse()
                    .ok()
            })
            .expect("应有拼接进度");
        let width = ((right - left) * scale).round() as u32;
        let layout =
            native_ui::overview::Layout::new(screen, selection, toolbar, (width, height), true)
                .expect("选区旁应有预览框");
        let x = f64::from(layout.image.x + layout.image.width / 2.).round();
        let y = f64::from(layout.image.y).round();
        let h = f64::from(layout.image.height);
        let top_dy = (h * 0.10).round();
        let bottom_dy = (h * 0.20).round();
        let bottom_y = (y + h).round();
        input.drag((x, y), (x, y + top_dy), 36);
        pause(250);
        input.drag((x, bottom_y), (x, bottom_y - bottom_dy), 36);
        pause(350);
        screenshot(&output.name, &dir.join("both-handles.png"));
        // 再滚一段，固定的下边界不能跟随新增内容；选区仍需穿透滚轮。
        input.move_to((left + right) / 2., (top + bottom) / 2.);
        for _ in 0..5 {
            input.scroll(1);
            pause(180);
        }
        pause(650);
        screenshot(&output.name, &dir.join("continued.png"));
        let rows = |dy: f64| (f64::from(height) * dy / h).round() as u32;
        (height, rows(top_dy), height - rows(bottom_dy))
    });
    check_browser();
    // 再次点击同一个按钮停止，拼接结果进入长图画布，工具栏仍在。
    click_tool(&ui, native_ui::Action::Longshot);
    pause(800);
    let canvas = screenshot(&output.name, &dir.join("canvas.png"));
    if matches!(case, LongshotCase::TrimLive | LongshotCase::TrimCanvas) {
        let log = std::fs::read_to_string(dir.join("editor.log")).unwrap();
        let (w, h) = log
            .lines()
            .find_map(|line| line.strip_prefix("babry: 长图画布 "))
            .expect("应进入长图画布")
            .split_once('x')
            .unwrap();
        let page: (u32, u32) = (w.parse().unwrap(), h.parse().unwrap());
        if let Some((old_height, first, end)) = live_range {
            assert!(page.1 > old_height, "调整手柄后仍应继续拼接");
            click_tool(&ui, native_ui::Action::Save);
            editor.wait();
            drop(browser);
            let result = newest_export(&dir.join("export"));
            println!(
                "采集时保留 {first}..{end}，整图从 {old_height} 增至 {}，导出 {}×{}",
                page.1,
                result.width(),
                result.height()
            );
            assert_eq!(result.width(), page.0);
            // 合成器对绝对指针坐标取整，允许一个逻辑像素的缩略图误差。
            let tolerance = (page.1 as f32 / (screen.1 as f32 * 0.45)).ceil() as u32;
            assert!(result.height().abs_diff(end - first) <= tolerance);
            assert!(
                decode_row(result.rgba(result.width() * 3 / 4, 0)).is_some_and(|row| row > 0),
                "顶部裁剪应移除吸顶标题和最初几行"
            );
            return;
        }
        let layout =
            native_ui::overview::Layout::new(screen, selection, toolbar, page, false).unwrap();
        let panel = layout.image;
        let x = f64::from(panel.x + panel.width / 2.);
        let y = f64::from(panel.y + panel.height);
        let dy = (f64::from(panel.height) * 0.2).round();
        input.drag((x, y), (x, y - dy), 24);
        pause(300);
        let dragged = screenshot(&output.name, &dir.join("dragged.png"));
        // 在缩略图的文字白底取样。底部被拖掉的部分应变暗，重置后恢复。
        let sample = |image: &ShmImage| {
            let px = ((x - 0.21 * f64::from(panel.width)) * scale).round() as u32;
            let py = ((y - dy * 0.5) * scale).round() as u32;
            (py - 4..py + 4)
                .map(|row| image.rgba(px, row)[0] as u32)
                .sum::<u32>()
        };
        assert!(
            sample(&dragged) * 2 < sample(&canvas),
            "拖动后应显示裁剪遮罩"
        );
        input.click(
            f64::from(layout.reset.x + 24.),
            f64::from(layout.reset.y + 13.),
        );
        pause(200);
        let reset = capture(&output.name);
        assert_eq!(sample(&reset), sample(&canvas), "重置应恢复原图");
        assert_nudge(&["shrink", "up", "8"]);
        assert_nudge(&["shrink", "down", "120"]);
        assert_nudge(&["expand", "down", "10"]);
        pause(250);
        screenshot(&output.name, &dir.join("trimmed.png"));
        click_tool(&ui, native_ui::Action::Save);
        editor.wait();
        drop(browser);
        let result = newest_export(&dir.join("export"));
        println!(
            "长图 {}x{}，裁剪后 {}x{}",
            page.0,
            page.1,
            result.width(),
            result.height()
        );
        assert_eq!((result.width(), result.height()), (page.0, page.1 - 118));
        return;
    }
    if matches!(case, LongshotCase::Rapid | LongshotCase::Recover) {
        click_tool(&ui, native_ui::Action::Save);
        editor.wait();
        drop(browser);
        let result = newest_export(&dir.join("export"));
        let trace = std::fs::read_to_string(dir.join("editor.log")).unwrap();
        println!(
            "快速滚动后高度 {}，未匹配帧数 {}",
            result.height(),
            trace.matches("长截图 Lost").count()
        );
        let warnings: Vec<_> = trace
            .lines()
            .filter_map(|line| line.strip_prefix("babry: 长截图重叠中断 "))
            .collect();
        if case == LongshotCase::Recover {
            assert_eq!(
                warnings,
                ["true", "false"],
                "提示应只出现一次，恢复时立即清除"
            );
        } else {
            assert!(warnings.is_empty(), "快速连续滚动不应显示中断提示");
        }
        assert!(f64::from(result.height()) > f64::from(region.height) * scale * 3.);
        check_longshot_rows(&result, scale);
        return;
    }
    // 长图编辑页：原位置原大小的窗口里滚动页面，再画一个矩形。
    input.move_to((left + right) / 2., (top + bottom) / 2.);
    for _ in 0..10 {
        input.scroll(1);
        pause(40);
    }
    pause(300);
    let paged = screenshot(&output.name, &dir.join("canvas-scrolled.png"));
    let probe = RectPx::new(
        ((left + 40.) * scale) as i32,
        ((top + 40.) * scale) as i32,
        ((right - left - 80.) * scale) as u32,
        ((bottom - top - 80.) * scale) as u32,
    );
    let moved = (probe.y..probe.bottom())
        .step_by(7)
        .filter(|&y| {
            let x = (probe.x + probe.width as i32 * 3 / 4) as u32;
            canvas.rgba(x, y as u32) != paged.rgba(x, y as u32)
        })
        .count();
    assert!(moved > 20, "滚轮应在窗口内滚动长图：{moved}");
    // 窗口外仍是原截图的遮罩，不随页面滚动。
    let outside = (5u32, (top * scale) as u32 + 50);
    assert_eq!(
        canvas.rgba(outside.0, outside.1),
        paged.rgba(outside.0, outside.1)
    );
    click_tool(&ui, native_ui::Action::Tool(2));
    let mark_y = (top + 150.).round();
    input.drag((left + 100., mark_y), (left + 300., mark_y + 120.), 30);
    let drawing_ui = native_ui::EditorUi { tool: 2, ..ui };
    click_tool(&drawing_ui, native_ui::Action::Save);
    editor.wait();
    drop(browser);

    let result = newest_export(&dir.join("export"));
    println!(
        "长截图 {}x{}，选区物理高度 {}",
        result.width(),
        result.height(),
        (f64::from(region.height) * scale) as u32
    );
    assert!(overlay.width() > 0);
    assert!(
        f64::from(result.height()) > f64::from(region.height) * scale * 2.5,
        "拼接高度不足：{}",
        result.height()
    );
    check_longshot_rows(&result, scale);
    // 矩形画在滚动后的位置：导出图里它的上边应在第一屏以下。只看页面左侧的
    // 白底文字区（色块在 45% 宽度之后），避免把红色色块当成矩形。
    let span = (60. * scale) as u32..(result.width() as f64 * 0.4) as u32;
    let red_rows: Vec<u32> = (0..result.height())
        .filter(|&y| span.clone().step_by(3).any(|x| red(result.rgba(x, y))))
        .collect();
    let first = *red_rows.first().expect("导出图应有矩形");
    let last = *red_rows.last().unwrap();
    println!("矩形位于第 {first}..{last} 行");
    // 矩形逻辑高度 120，物理约 150；上边位置 = 窗口内 150 逻辑像素 + 滚动量。
    assert!(
        (f64::from(last - first) - 120. * scale).abs() < 12.,
        "矩形高度"
    );
    assert!(
        f64::from(first) > (150. + 80.) * scale,
        "矩形应位于滚动后的页面位置：{first}"
    );
    println!("长截图通过: {}", dir.display());
}

fn check_longshot_rows(result: &ShmImage, scale: f64) {
    // 解码右侧色块列：序号必须逐一递增，每行高度一致，标题栏只出现在顶部。
    let x = result.width() * 3 / 4;
    let row_px = LONGSHOT_ROW_CSS * scale;
    let mut runs: Vec<(u32, u32)> = Vec::new();
    let mut header_rows = Vec::new();
    for y in 0..result.height() {
        let p = result.rgba(x, y);
        if p[..3]
            .iter()
            .zip(LONGSHOT_HEADER)
            .all(|(a, b)| a.abs_diff(b) <= 12)
        {
            header_rows.push(y);
        }
        let Some(index) = decode_row(p) else { continue };
        match runs.last_mut() {
            Some((last, count)) if *last == index => *count += 1,
            _ => runs.push((index, 1)),
        }
    }
    println!(
        "色块序号 {}..{}，共 {} 段；标题栏行 {:?}",
        runs.first().unwrap().0,
        runs.last().unwrap().0,
        runs.len(),
        header_rows.first().zip(header_rows.last())
    );
    for pair in runs.windows(2) {
        assert_eq!(pair[1].0, pair[0].0 + 1, "序号不连续：{pair:?}");
    }
    for &(index, count) in &runs[1..runs.len() - 1] {
        assert!(
            (f64::from(count) - row_px).abs() <= 3.0,
            "第 {index} 行高度 {count}，应约为 {row_px:.1}"
        );
    }
    assert!(runs.len() > 20, "拼接出的行太少：{}", runs.len());
    let header_end = header_rows.last().copied().unwrap_or(0);
    assert!(
        f64::from(header_end) < 80.0 * scale,
        "吸顶标题栏不应出现在拼接结果中部：最后一行 {header_end}"
    );
}
