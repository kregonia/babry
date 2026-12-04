/// 在专用桌面铺一张已知的纹理，测量新笔迹在松手前是否已经出现在屏幕。
/// 不能只测移动事件或导出：否则会漏掉拖动时完全不刷帧的问题。
#[test]
#[ignore = "needs a dedicated interactive desktop; sends pointer events and opens a fixture pin"]
fn effects_follow_pointer_over_stacked_history() {
    use native_ui::{Action, EditorUi, Menu};
    let (temp, dir) = directory("effects-follow");
    let desk = PreviewDesk::new();
    let output = &desk.output;
    let screen = (output.width, output.height);
    assert!(screen.0 >= 960 && screen.1 >= 600);
    let scale = f64::from(output.scale);
    let px = |x: f64| (x * scale).round() as u32;
    let (w, h) = (px(f64::from(screen.0)), px(f64::from(screen.1)));
    let texture = temp.path().join("texture.png");
    {
        let mut e = png::Encoder::new(File::create(&texture).unwrap(), w, h);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        let mut writer = e.write_header().unwrap();
        let mut stream = writer.stream_writer().unwrap();
        for y in 0..h {
            let row: Vec<u8> = (0..w)
                .flat_map(|x| {
                    let c = if (x / 3 + y / 3) % 2 == 0 { 32 } else { 222 };
                    [c, c, c]
                })
                .collect();
            std::io::Write::write_all(&mut stream, &row).unwrap();
        }
        stream.finish().unwrap();
        writer.finish().unwrap();
    }
    let mut pin_command = Command::new(binary());
    let _pin = Editor(
        pin_command
            .args(["--pin"])
            .arg(&texture)
            .env("BABRY_MEMORY_LIMITS", "0")
            .stdin(Stdio::null())
            .stderr(File::create(dir.join("fixture.log")).unwrap())
            .spawn()
            .unwrap(),
    );
    pause(600);
    let fixture = desk.frame();
    assert!(
        fixture.rgba(w / 2, h / 2)[0].abs_diff(fixture.rgba(w / 2 + 3, h / 2)[0]) > 100,
        "纹理贴图未呈现"
    );
    let cfg = temp.path().join("config/babry");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("config.toml"), "[tools.mosaic]\ndefault = 64\n[tools.blur]\ndefault = 64\nstrength_default = 20\n[tools.eraser]\ndefault = 36\n[tools.pen]\ndefault = 12\n[tools.highlighter]\ndefault = 9\n").unwrap();
    let save = temp.path().join("export");
    let mut editor = Editor(
        Command::new(binary())
            .args(["--standalone", "--screen", "--save-dir"])
            .arg(&save)
            .env("XDG_CONFIG_HOME", cfg.parent().unwrap())
            .env("BABRY_TRACE_STROKES", "1")
            .stdin(Stdio::null())
            .stderr(File::create(dir.join("editor.log")).unwrap())
            .spawn()
            .unwrap(),
    );
    pause(650);
    assert!(editor.0.try_wait().unwrap().is_none());
    let mut ui = EditorUi {
        editing: true,
        ..Default::default()
    };
    let selection = native_ui::BoxF {
        x: 0.,
        y: 0.,
        width: screen.0 as f32,
        height: screen.1 as f32,
    };
    // 工具行高度会随所选工具变化，先停靠到固定位置再执行菜单与切换。
    let b = ui.toolbar(screen, selection);
    let parked = (
        (f64::from(screen.0) - f64::from(b.width)) / 2.,
        f64::from(screen.1) - 170.,
    );
    desk.drag(
        (f64::from(b.x) + 18., f64::from(b.y) + 24.),
        (parked.0 + 18., parked.1 + 24.),
    );
    ui.toolbar_position = Some((parked.0 as f32, parked.1 as f32));
    let choose = |ui: &mut EditorUi, action: Action| {
        let b = ui.toolbar(screen, selection);
        let y = f64::from(b.y) + 24.;
        let hit: Vec<_> = (0..b.width as u32)
            .map(|i| f64::from(b.x) + f64::from(i))
            .filter(|&x| ui.hit(screen, selection, (x, y)) == Some(action))
            .collect();
        desk.click((hit[hit.len() / 2], y));
        pause(120);
        if let Action::Tool(tool) = action {
            ui.tool = tool;
        }
    };
    let set_effect = |ui: &mut EditorUi, effect: u8| {
        choose(ui, Action::Open(Menu::Effects));
        let menu = ui.menu_box(screen, selection, Menu::Effects);
        desk.click((
            f64::from(menu.x) + 56.,
            f64::from(menu.y) + 25. + 36. * f64::from(effect),
        ));
        pause(120);
        ui.tool = 8;
        ui.effect = effect;
    };
    let probe = |name: &str, from: (f64, f64), to: (f64, f64)| {
        let before = desk.frame();
        desk.move_to(from);
        pause(24);
        desk.button(true);
        pause(60);
        let mut timings = Vec::new();
        for n in 1..=3 {
            let x = from.0 + (to.0 - from.0) * f64::from(n) / 3.;
            let at = (x, to.1);
            let started = Instant::now();
            desk.move_to(at);
            // 向左留 12 px：检查笔尖附近，但不把圆头边缘舍入当作延迟。
            let x = px(x - 12.);
            let y = px(at.1);
            let probe = RectPx::new(x as i32 - 5, y as i32 - 3, 11, 7);
            let mut seen = false;
            let mut changed = 0;
            while started.elapsed() < Duration::from_millis(500) {
                let partial = desk.input.is_none();
                let now = if partial {
                    desk.x11_frame(probe)
                } else {
                    desk.frame()
                };
                changed = (x - 5..=x + 5)
                    .flat_map(|xx| (y - 3..=y + 3).map(move |yy| (xx, yy)))
                    .filter(|&(x, y)| {
                        let a = before.rgba(x, y);
                        let b = if partial {
                            now.rgba(x - probe.x as u32, y - probe.y as u32)
                        } else {
                            now.rgba(x, y)
                        };
                        (0..3).any(|i| a[i].abs_diff(b[i]) > 16)
                    })
                    .count();
                seen = changed >= 35;
                if seen {
                    break;
                }
                pause(4);
            }
            timings.push(started.elapsed().as_secs_f64() * 1000.);
            if !seen {
                desk.button(false);
                desk.shot(&dir.join(format!("{name}-failed.png")));
                panic!("{name} 拖动时第 {n} 段未更新，变化像素：{changed}，测试点 ({x}, {y})");
            }
        }
        desk.button(false);
        pause(125);
        println!("{name}: 拖动期间输入到截屏检测 {timings:?} ms");
        desk.shot(&dir.join(format!("{name}.png")));
    };
    set_effect(&mut ui, 0);
    probe("mosaic", (172., 185.), (812., 185.));
    set_effect(&mut ui, 1);
    probe("blur", (172., 280.), (812., 280.));
    for i in 0..14 {
        if ui.effect != (i % 2) {
            set_effect(&mut ui, i % 2);
        }
        let y = 252. + f64::from(i) * 4.;
        desk.drag((172., y), (812., y));
    }
    choose(&mut ui, Action::Tool(1));
    probe("pen-after-effects", (172., 272.), (812., 272.));
    choose(&mut ui, Action::Tool(7));
    probe("highlighter-after-effects", (172., 304.), (812., 304.));
    choose(&mut ui, Action::Tool(12));
    probe("eraser-after-effects", (172., 272.), (482., 272.));
    // 验证导出图片：擦除区露出原纹理，剩余红色画笔、隐私效果仍存在。
    choose(&mut ui, Action::Save);
    editor.wait();
    let trace = std::fs::read_to_string(dir.join("editor.log")).unwrap();
    assert!(
        trace
            .lines()
            .any(|line| line.contains("笔迹开始 tool=1 ") && line.ends_with("history=16")),
        "必须实际叠加 16 笔后再测试画笔，而不是漏点效果菜单：{trace}"
    );
    let path = std::fs::read_dir(save)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::copy(&path, dir.join("export.png")).unwrap();
    let png = ShmImage::read_png(&path).unwrap();
    assert_eq!((png.width(), png.height()), (w, h));
    assert!(red(png.rgba(px(700.), px(272.))));
    assert_eq!(
        png.rgba(px(300.), px(272.)),
        fixture.rgba(px(300.), px(272.))
    );
    assert!(png.rgba(px(400.), px(185.))[0].abs_diff(fixture.rgba(px(400.), px(185.))[0]) > 40);
}
