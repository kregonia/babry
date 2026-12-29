/// 独立的可交互会话：实际 GPUI 窗口 → 配置落盘 → 原生截图 → PNG。
/// 不往用户配置目录写入任何内容；Wayland 支持 KDE / wlr，X11 使用 xdotool。
struct PreviewDesk {
    output: compositor::OutputInfo,
    input: Option<Input>,
    display: String,
}
impl PreviewDesk {
    fn new() -> Self {
        let output = compositor::select_output(&compositor::outputs().unwrap(), None).unwrap();
        let input =
            (!babry::clipboard::x11_session()).then(|| Input::new((output.width, output.height)));
        Self {
            output,
            input,
            display: std::env::var("DISPLAY").unwrap_or_default(),
        }
    }
    fn click(&self, p: (f64, f64)) {
        if let Some(input) = &self.input {
            input.click(p.0, p.1);
        } else {
            xdo(
                &self.display,
                &[
                    "mousemove",
                    &p.0.round().to_string(),
                    &p.1.round().to_string(),
                    "click",
                    "1",
                ],
            );
            pause(100);
        }
    }
    fn drag(&self, from: (f64, f64), to: (f64, f64)) {
        if let Some(input) = &self.input {
            input.drag(from, to, 28);
        } else {
            xdo(
                &self.display,
                &[
                    "mousemove",
                    &from.0.to_string(),
                    &from.1.to_string(),
                    "mousedown",
                    "1",
                    "mousemove",
                    &to.0.to_string(),
                    &to.1.to_string(),
                    "mouseup",
                    "1",
                ],
            );
            pause(100);
        }
    }
    fn key(&self, code: u32, name: &str, ctrl: bool) {
        if let Some(input) = &self.input {
            input.key(code, name, ctrl);
        } else {
            let key = if ctrl {
                format!("ctrl+{name}")
            } else {
                name.to_string()
            };
            xdo(&self.display, &["key", &key]);
            pause(100);
        }
    }
    fn move_to(&self, p: (f64, f64)) {
        if let Some(input) = &self.input {
            input.move_to(p.0, p.1);
        } else {
            xdo(
                &self.display,
                &[
                    "mousemove",
                    &p.0.round().to_string(),
                    &p.1.round().to_string(),
                ],
            );
        }
    }
    fn button(&self, down: bool) {
        if let Some(input) = &self.input {
            input.button(0x110, down);
        } else {
            xdo(
                &self.display,
                &[if down { "mousedown" } else { "mouseup" }, "1"],
            );
        }
    }
    fn frame(&self) -> ShmImage {
        if self.input.is_some() {
            return capture(&self.output.name);
        }
        self.x11_frame(RectPx::new(0, 0, self.output.width, self.output.height))
    }
    fn x11_frame(&self, mut region: RectPx) -> ShmImage {
        use x11rb::connection::Connection;
        let (conn, index) = babry::x11::connect().unwrap();
        region.x += self.output.x;
        region.y += self.output.y;
        babry::x11::capture(&conn, conn.setup().roots[index].root, region).unwrap()
    }
    fn shot(&self, path: &Path) -> ShmImage {
        let image = self.frame();
        export::save_png(
            path,
            &image,
            RectPx::new(0, 0, image.width(), image.height()),
            &[],
            &mut Fonts::new(),
        )
        .unwrap();
        image
    }
}

/// 从侧栏选中行和纸张底色测量窗口，不假设窗口位置、品牌图标或 X11 DPI。
fn preview_geometry(image: &ShmImage) -> (f64, f64, f64, f64, f64) {
    fn bounds(image: &ShmImage, area: RectPx, color: [u8; 3]) -> RectPx {
        let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, 0, 0);
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                if image.rgba(x as u32, y as u32)[..3] == color {
                    l = l.min(x);
                    t = t.min(y);
                    r = r.max(x);
                    b = b.max(y);
                }
            }
        }
        assert!(l <= r && t <= b, "没有找到界面颜色 {color:?}");
        RectPx::new(l, t, (r - l + 1) as u32, (b - t + 1) as u32)
    }
    let full = RectPx::new(0, 0, image.width(), image.height());
    let rail = bounds(image, full, [237, 244, 252]);
    let page = bounds(image, full, [247, 250, 255]);
    let selected = bounds(image, rail, [207, 231, 255]);
    let scale = ((f64::from(selected.height) / 32.) * 12.).round() / 12.;
    assert!((0.9..=4.).contains(&scale));
    let w = f64::from(page.right() - rail.x) / scale;
    assert!(
        (f64::from(rail.width) / scale - if w < 610. { 121. } else { 147. }).abs() < 2.,
        "左栏没有独立占据预期宽度"
    );
    (
        f64::from(rail.x),
        f64::from(rail.y),
        scale,
        w,
        f64::from(rail.height) / scale,
    )
}

/// 从未选中轨道的连续像素和左侧已选轨道找拖动端点，不依赖标题文字折行。
fn preview_slider(
    image: &ShmImage,
    area: RectPx,
    control: [u8; 3],
    accent: [u8; 3],
) -> (u32, u32, u32) {
    let mut best = (0, 0, 0);
    for y in area.y as u32..area.bottom() as u32 {
        let mut run = 0;
        for x in area.x as u32..area.right() as u32 {
            if image.rgba(x, y)[..3] == control {
                run += 1;
                if run > best.0 {
                    best = (run, x, y);
                }
            } else {
                run = 0;
            }
        }
    }
    assert!(best.0 > area.width / 2, "没有找到滑轨");
    let (_, r, y) = best;
    let l = (area.x as u32..r)
        .find(|&x| image.rgba(x, y)[..3] == accent)
        .expect("没有找到滑轨起点");
    (l, r, y)
}

#[test]
#[ignore = "GPUI release binaries and dedicated interactive KDE/niri/X11 test desktop required"]
fn gpui_preview_bubbles() {
    let (temp, dir) = directory("gpui-bubbles");
    let file = temp.path().join("babry/config.toml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let source = "[gui]\nappearance = 'light'\ntheme = 'default'\n[ocr]\nautostart = false\n";
    std::fs::write(&file, source).unwrap();
    let desk = PreviewDesk::new();
    let native = std::fs::canonicalize(binary()).unwrap();
    assert!(
        native.with_file_name("babry-gui").is_file(),
        "请先运行 ui/console/build.sh"
    );
    let mut gui = Editor(
        Command::new(&native)
            .arg("--settings")
            .env("XDG_CONFIG_HOME", temp.path())
            .env("BABRY_THEME_DIR", native.parent().unwrap().join("themes"))
            .env("BABRY_NO_DESKTOP_INSTALL", "1")
            .stderr(File::create(dir.join("settings.log")).unwrap())
            .spawn()
            .unwrap(),
    );
    pause(950);
    assert!(
        gui.0.try_wait().unwrap().is_none(),
        "工作台启动失败或已存在"
    );
    let (x0, y0, scale, w, h) = preview_geometry(&desk.frame());
    let output = f64::from(desk.output.scale);
    let ui = |x: f64, y: f64| ((x0 + x * scale) / output, (y0 + y * scale) / output);
    let (rail, inset) = if w < 610. { (122., 14.) } else { (148., 20.) };
    desk.click(ui(rail / 2., 154.));
    pause(150);
    // X11 的窗口 DPI 可独立于截图分辨率变化。用窗口比例定位控件，
    // 用输出比例核对原生笔宽，不能拿预览自身的缩放作为期望值。
    let px = |n: f64| (n * scale).round() as u32;
    let stroke = |n: u32| (f64::from(n) * output).round().max(1.) as u32;
    let area = RectPx::new(
        (x0 + rail * scale) as i32,
        (y0 + 230. * scale) as i32,
        px(w - rail),
        px(h.min(400.) - 230.),
    );
    let accent = [43, 130, 217];
    let idle = desk.shot(&dir.join("idle.png"));
    let (l, r, y) = preview_slider(&idle, area, [232, 240, 249], accent);
    let at = |n: u32| {
        let x = f64::from(l) + f64::from(r - l + 1) * f64::from(n - 1) / 63.;
        ((x / output).round(), (f64::from(y) / output).round())
    };

    // 气泡在窗口边缘会偏离手柄，甚至延伸到侧栏。通过气泡底色找样张中轴。
    let measure = |image: &ShmImage| {
        let (mut left, mut right) = (image.width(), 0);
        let bottom = y.saturating_sub(px(23.));
        for x in x0 as u32..x0 as u32 + px(w) {
            if image.rgba(x, bottom)[..3] == [229, 241, 255] {
                left = left.min(x);
                right = right.max(x);
            }
        }
        if left > right {
            return None;
        }
        let top = bottom.saturating_sub(px(26.));
        let mut widths = Vec::new();
        let mut run = 0;
        for row in top.saturating_sub(px(100.))..=top {
            if image.rgba(left.midpoint(right), row)[..3] == accent {
                run += 1;
            } else {
                if run >= stroke(3) {
                    widths.push(run);
                }
                run = 0;
            }
        }
        Some(widths)
    };
    // 在 300 ms 悬停延迟两侧分别取帧，给合成器留出呈现时间。
    desk.move_to(at(4));
    pause(100);
    assert_eq!(measure(&desk.frame()), None, "悬停不应立即弹出");
    pause(350);
    assert_eq!(
        measure(&desk.shot(&dir.join("hover.png"))),
        Some(vec![stroke(4)])
    );

    // 在松手前逐档截取，尤其检查旧样张停止变粗的 12 → 13 px 边界。
    desk.button(true);
    pause(40);
    let samples = [12, 13, 32, 64].map(|n| {
        desk.move_to(at(n));
        pause(120);
        (n, measure(&desk.shot(&dir.join(format!("pen-{n}.png")))))
    });
    desk.button(false);
    for (n, sample) in samples {
        assert_eq!(sample, Some(vec![stroke(n)]), "画笔 {n} px");
    }
    pause(400);
    let released = desk.shot(&dir.join("released.png"));
    assert_eq!(measure(&released), None, "松手后不应重新悬停");
    // 小窗口中轨道下方可能是页脚分隔线。与获取焦点前的同一位置比对，
    // 保证焦点提示仅在手柄上，不给轨道中段增加整行描边。
    let mid = l.midpoint(r);
    for row in y - px(13.)..=y + px(13.) {
        if row.abs_diff(y) > px(5.) {
            assert_eq!(released.rgba(mid, row), idle.rgba(mid, row), "滑块仍有外框");
        }
    }

    // 移开鼠标，确保接下来的短显仅来自键盘，并在 1200 ms 后消失。
    desk.move_to(ui(10., 10.));
    desk.key(105, "Left", false);
    pause(600);
    assert_eq!(
        measure(&desk.shot(&dir.join("left.png"))),
        Some(vec![stroke(63)])
    );
    desk.move_to(ui(30., 30.));
    pause(700);
    assert_eq!(measure(&desk.frame()), None, "移动鼠标不应延长微调预览");

    desk.click(ui(rail + inset + 64., 130.));
    desk.move_to(at(4));
    pause(450);
    assert_eq!(
        measure(&desk.shot(&dir.join("rectangle.png"))),
        Some(vec![stroke(4), stroke(4)]),
        "矩形预览中轴应穿过上下两条边框"
    );
    assert_eq!(std::fs::read_to_string(file).unwrap(), source);
}

#[test]
#[ignore = "GPUI release binaries and dedicated interactive KDE/niri/X11 test desktop required"]
fn gpui_settings_capture_and_memory() {
    let (temp, dir) = directory("gpui-preview");
    let cfg = temp.path().join("config");
    let export_dir = cfg.join("babry/截图");
    let file = cfg.join("babry/config.toml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let source = "# 保留用户注释\nsave_dir = '截图'\n[gui]\nappearance = 'light'\n[tools.pen]\ndefault = 4 # stroke\n";
    std::fs::write(&file, source).unwrap();
    let desk = PreviewDesk::new();
    let screen = (desk.output.width, desk.output.height);
    assert!(
        babry::daemon::send(&babry::daemon::Request::Status)
            .unwrap()
            .is_none(),
        "请使用没有运行 Babry 后台的专用测试会话"
    );
    let native = std::fs::canonicalize(binary()).unwrap();
    assert!(
        native.with_file_name("babry-gui").is_file(),
        "请先运行 ui/console/build.sh"
    );
    use std::os::unix::process::CommandExt;
    let start = |arg: &str, group: i32| {
        let mut c = Command::new(&native);
        c.process_group(group)
            .env("XDG_CONFIG_HOME", &cfg)
            .env_remove("BABRY_SAVE_DIR")
            .arg(arg)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(
                File::create(dir.join(format!("{}.log", arg.trim_start_matches('-')))).unwrap(),
            );
        Editor(c.spawn().unwrap())
    };
    let mut daemon = start("--daemon", 0);
    let group = daemon.0.id();
    let launch = |arg: &str| start(arg, group as i32);
    // 测试失败也只清理本次新建的进程组，不向真实桌面发送按键或信号。
    struct Cleanup(i32);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            unsafe {
                libc::kill(-self.0, libc::SIGTERM);
            }
        }
    }
    let _cleanup = Cleanup(group as i32);
    let meter = gui_memory::Meter::new(group);
    pause(300);
    let baseline = desk.shot(&dir.join("desktop.png"));
    meter.phase(gui_memory::PANEL);
    let mut gui = launch("--gui");
    pause(950);
    assert!(gui.0.try_wait().unwrap().is_none(), "工作台启动失败");
    let home = desk.shot(&dir.join("home.png"));
    let origin = preview_geometry(&home);
    println!("origin={origin:?}; output={:?}", desk.output);
    let ui = |x: f64, y: f64| {
        (
            (origin.0 + x * origin.2) / f64::from(desk.output.scale),
            (origin.1 + y * origin.2) / f64::from(desk.output.scale),
        )
    };
    let (w, h) = (origin.3, origin.4);
    let rail = if w < 610. { 122. } else { 148. };
    let nav = |y| ui(rail / 2., y);
    let inset = if w < 610. { 14. } else { 20. };
    let mut reopen = launch("--settings");
    reopen.wait();
    pause(150);
    desk.shot(&dir.join("general.png"));
    desk.click(nav(154.));
    pause(180);
    desk.shot(&dir.join("tools-light.png"));
    // 切换主题即时预览；实际点击保存后关闭并重新进入，验证不是只改了窗口配色。
    desk.click(nav(186.));
    pause(120);
    desk.shot(&dir.join("ocr.png"));
    // 尚未安装引擎也可以先关闭自启动。下方的复制选项在小窗口里需要滚动。
    desk.click(ui(w - inset - 34., 85.));
    if h < 580. {
        desk.move_to(ui(rail + inset + 40., 150.));
        if let Some(input) = &desk.input {
            input.scroll(12);
        } else {
            xdo(&desk.display, &["click", "--repeat", "12", "5"]);
        }
        pause(300);
    }
    desk.click(ui(w - inset - 36., (h - 114.).min(460.)));
    desk.click(nav(122.));
    desk.click(ui(w - inset - 32., 105.));
    pause(140);
    desk.click(ui(w - 53., h - 21.));
    pause(100);
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(
        saved.contains("dark")
            && saved.contains("autostart = false")
            && saved.contains("after_copy = \"close\""),
        "外观或 OCR 设置未保存：{saved}"
    );
    desk.key(1, "Escape", false);
    gui.wait();
    gui = launch("--settings");
    pause(850);
    let dark = desk.shot(&dir.join("general-dark.png"));
    assert_eq!(
        dark.rgba(
            (origin.0 + (rail + 5.) * origin.2) as u32,
            (origin.1 + 86. * origin.2) as u32
        )[..3],
        [15, 16, 18]
    );
    desk.click(nav(54.));
    pause(160);
    desk.shot(&dir.join("home-dark.png"));
    desk.click(nav(154.));
    pause(150);
    // 直接点选常显标签，确认选中底色换到矩形，再返回画笔。
    let chip_x = rail + inset + 64.;
    desk.click(ui(chip_x, 130.));
    let shapes = desk.shot(&dir.join("tool-rectangle.png"));
    // 不取圆角边缘的单个像素，X11 高 DPI 的抗锯齿可能改变该像素。
    let selected_pixels = |image: &ShmImage, y: u32| {
        (0..36)
            .flat_map(|dx| (y..y + 14).map(move |dy| (dx, dy)))
            .filter(|&(dx, dy)| {
                let [r, g, b, _] = image.rgba(
                    (origin.0 + (chip_x - 12. + f64::from(dx)) * origin.2) as u32,
                    (origin.1 + f64::from(dy) * origin.2) as u32,
                );
                // 按下时强调色以 82% 不透明度叠在卡片上，允许通道取整的偏差。
                [[139u8, 182, 223], [119, 154, 188]].iter().any(|c| {
                    r.abs_diff(c[0]) <= 2 && g.abs_diff(c[1]) <= 2 && b.abs_diff(c[2]) <= 2
                })
            })
            .count()
    };
    assert!(
        selected_pixels(&shapes, 124) > 150 && selected_pixels(&shapes, 97) < 30,
        "矩形标签应该取代画笔成为选中项"
    );
    desk.click(ui(chip_x, 103.));
    let tools = desk.shot(&dir.join("tools.png"));
    let scale = f64::from(desk.output.scale);
    let (l, r, y) = preview_slider(
        &tools,
        RectPx::new(
            (origin.0 + (rail + inset) * origin.2) as i32,
            (origin.1 + 234. * origin.2) as i32,
            ((w - rail - 2. * inset) * origin.2) as u32,
            ((h.min(355.) - 35. - 234.) * origin.2) as u32,
        ),
        [98, 107, 119],
        [139, 182, 223],
    );
    let at = |v: f64| {
        (
            (f64::from(l) + f64::from(r - l) * v) / scale,
            f64::from(y) / scale,
        )
    };
    desk.drag(at(3. / 63.), at(8. / 63.));
    desk.key(106, "Right", false);
    // 滑动到 9，键盘右箭头精调至 10。Esc 和外部快捷键都不能丢掉草稿。
    desk.key(1, "Escape", false);
    assert!(gui.0.try_wait().unwrap().is_none());
    let mut rejected = launch("--region");
    assert!(!rejected.0.wait().unwrap().success());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), saved);
    desk.shot(&dir.join("pending-settings.png"));
    desk.click(ui(w - 53., h - 21.));
    pause(200);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("10 # stroke") && text.contains("# 保留用户注释"),
        "{text}"
    );
    desk.shot(&dir.join("saved-settings.png"));
    desk.click(nav(54.));
    pause(160);
    meter.phase(gui_memory::HANDOFF);
    desk.click(ui(rail + inset + 85., 151.));
    gui.wait();
    let busy = || {
        babry::daemon::send(&babry::daemon::Request::Status)
            .unwrap()
            .unwrap()
            .message
            .contains("正在处理")
    };
    pause(350);
    assert!(busy(), "按钮没有启动原生截图");
    meter.phase(gui_memory::EDITOR);
    let selection = native_ui::BoxF {
        x: 0.,
        y: 0.,
        width: screen.0 as f32,
        height: screen.1 as f32,
    };
    let idle = native_ui::EditorUi {
        editing: true,
        ..Default::default()
    };
    let bar = idle.toolbar(screen, selection);
    let pen = (0..bar.width as u32)
        .map(|dx| (f64::from(bar.x) + f64::from(dx), f64::from(bar.y) + 25.))
        .find(|&p| idle.hit(screen, selection, p) == Some(native_ui::Action::Tool(1)))
        .unwrap();
    desk.click((pen.0 + 6., pen.1));
    desk.drag((260., 280.), (620., 280.));
    pause(160);
    desk.shot(&dir.join("editor.png"));
    let active = native_ui::EditorUi {
        editing: true,
        tool: 1,
        ..Default::default()
    };
    let find = |action| {
        let b = active.toolbar(screen, selection);
        (0..b.width as u32)
            .map(|i| (f64::from(b.x) + f64::from(i), f64::from(b.y) + 24.))
            .find(|&p| active.hit(screen, selection, p) == Some(action))
            .unwrap()
    };
    let more = find(native_ui::Action::Open(native_ui::Menu::Shapes));
    desk.click((more.0 + 4., more.1));
    pause(160);
    desk.shot(&dir.join("toolbar-menu.png"));
    let menu = active.menu_box(screen, selection, native_ui::Menu::Shapes);
    desk.click((f64::from(menu.x) + 60., f64::from(menu.y) + 24.));
    let blue = find(native_ui::Action::Color(native_ui::QUICK_COLORS[2]));
    desk.click((blue.0 + 10., blue.1));
    desk.drag((680., 340.), (820., 410.));
    desk.key(31, "s", true);
    let wait_idle = || {
        let until = Instant::now() + Duration::from_secs(8);
        while busy() {
            assert!(Instant::now() < until, "编辑器没有退出");
            pause(30);
        }
    };
    wait_idle();
    let out = std::fs::read_dir(&export_dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::copy(&out, dir.join("export.png")).unwrap();
    let png = ShmImage::read_png(&out).unwrap();
    assert_eq!(
        (png.width(), png.height()),
        (baseline.width(), baseline.height())
    );
    let scale = f64::from(png.width()) / f64::from(screen.0);
    let px = |x: f64| (x * scale).round() as u32;
    let thick = (px(240.)..px(320.))
        .filter(|&y| red(png.rgba(px(460.), y)) && !red(baseline.rgba(px(460.), y)))
        .count();
    assert!(
        (px(330.)..px(351.)).any(|y| {
            let c = png.rgba(px(750.), y);
            c[2] > 230 && c[0] < 45 && c[1] > 100 && c[1] < 160
        }),
        "选择快捷色后应导出蓝色矩形"
    );
    println!("导出笔迹宽度 {thick} 物理像素");
    assert!((thick as f64 - 10. * scale).abs() <= 1.0);
    // 原工作台范围内逐点对比桌面背景，不能把 GPUI 窗口或标注工具栏导出。
    let mut mismatches = 0;
    let mut total = 0;
    for y in
        (origin.1 as u32..((origin.1 + origin.2 * (h - 25.)) as u32).min(png.height())).step_by(6)
    {
        for x in (origin.0 as u32..((origin.0 + origin.2 * (w - 25.)) as u32).min(png.width()))
            .step_by(6)
        {
            if ((px(250.)..=px(630.)).contains(&x) && (px(270.)..=px(290.)).contains(&y))
                || ((px(670.)..=px(830.)).contains(&x) && (px(330.)..=px(420.)).contains(&y))
            {
                continue;
            }
            let (a, b) = (baseline.rgba(x, y), png.rgba(x, y));
            mismatches += usize::from((0..3).any(|i| a[i].abs_diff(b[i]) > 10));
            total += 1;
        }
    }
    println!("原工作台范围内与桌面不同：{mismatches}/{total}");
    assert!(total > 1000 && mismatches * 100 < total);
    meter.phase(gui_memory::REGION);
    let mut panel = launch("--settings");
    pause(650);
    let mut hotkey = launch("--region");
    hotkey.wait();
    panel.wait();
    pause(350);
    assert!(busy(), "外部快捷键未启动区域截图");
    // 先让原生层拿到指针 enter；嵌套合成器可能把首次 motion 和按下合并。
    desk.move_to((161., 151.));
    pause(100);
    desk.drag((160., 150.), (720., 550.));
    desk.shot(&dir.join("region.png"));
    let region = native_ui::BoxF {
        x: 160.,
        y: 150.,
        width: 560.,
        height: 400.,
    };
    let bar = idle.toolbar(screen, region);
    let save_button = (0..bar.width as u32)
        .map(|i| (f64::from(bar.x) + f64::from(i), f64::from(bar.y) + 24.))
        .find(|&p| idle.hit(screen, region, p) == Some(native_ui::Action::Save))
        .unwrap();
    desk.click((save_button.0 + 12., save_button.1));
    wait_idle();
    let mut sizes = Vec::new();
    for path in std::fs::read_dir(&export_dir).unwrap() {
        let p = ShmImage::read_png(&path.unwrap().path()).unwrap();
        sizes.push((p.width(), p.height()));
    }
    assert!(
        sizes
            .iter()
            .any(|&(w, h)| w.abs_diff(px(560.)) <= 2 && h.abs_diff(px(400.)) <= 2),
        "{sizes:?}"
    );
    meter.phase(gui_memory::RETURNED);
    pause(500);
    let report = meter.finish();
    std::fs::write(
        dir.join("memory.json"),
        serde_json::to_string_pretty(&report).unwrap(),
    )
    .unwrap();
    let mut stop = launch("--stop-daemon");
    stop.wait();
    daemon.wait();
}
