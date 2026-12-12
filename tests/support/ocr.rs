#[test]
#[ignore = "needs an interactive test Wayland compositor; sends pointer and keyboard events"]
fn ocr_panel_selects_text() {
    let (_temp, dir) = directory("ocr");
    let cfg = dir.join("config");
    std::fs::create_dir_all(cfg.join("babry")).unwrap();
    std::fs::write(
        cfg.join("babry/config.toml"),
        r#"
[gui]
appearance = "dark"
[ocr]
command = ["sh", "-c", "printf '这是一句\\n完整的话。\\n下一行。'"]
"#,
    )
    .unwrap();
    let output = compositor::select_output(&compositor::outputs().unwrap(), None).unwrap();
    let size = (output.width, output.height);
    let input = Input::new(size);
    let ui = native_ui::EditorUi {
        editing: true,
        ocr_enabled: true,
        ..Default::default()
    };
    let selection = native_ui::BoxF {
        width: size.0 as f32,
        height: size.1 as f32,
        ..Default::default()
    };
    let bar = ui.toolbar(size, selection);
    let button = (0..size.0)
        .flat_map(|x| {
            (0..bar.height as u32)
                .step_by(8)
                .map(move |y| (x as f64, f64::from(bar.y) + y as f64))
        })
        .find(|&p| ui.hit(size, selection, p) == Some(native_ui::Action::Ocr))
        .unwrap();
    let mut editor = Editor(
        Command::new(binary())
            .args(["--standalone", "--screen"])
            .env("XDG_CONFIG_HOME", &cfg)
            .stderr(File::create(dir.join("editor.log")).unwrap())
            .spawn()
            .unwrap(),
    );
    pause(600);
    input.click(button.0 + 10., button.1 + 10.);
    pause(550);
    let paste = || {
        let copied = Command::new("wl-paste")
            .args(["--no-newline", "--type", "text"])
            .output()
            .unwrap();
        assert!(copied.status.success(), "{:?}", copied.stderr);
        String::from_utf8(copied.stdout).unwrap()
    };
    screenshot(&output.name, &dir.join("result.png"));
    let full = "这是一句完整的话。\n下一行。";
    assert_eq!(paste(), full);
    // 从第二行向上反选第一行的一部分，不能触发编辑器的 PNG 复制。
    let x = f64::from(size.0) * 0.5 - 252.;
    let y = f64::from(bar.y) - 196. + 66.;
    let offset = f64::from(Fonts::new().measure("这是一句", 16., f32::INFINITY).0);
    input.drag((x + 160., y + 26.), (x + offset, y), 12);
    screenshot(&output.name, &dir.join("selected.png"));
    input.key(46, "c", true);
    assert_eq!(paste(), "完整的话。\n下一行。");
    input.key(30, "a", true);
    input.key(46, "c", true);
    assert_eq!(paste(), full);
    assert!(editor.0.try_wait().unwrap().is_none());
    input.key(1, "Escape", false);
    input.key(1, "Escape", false);
    editor.wait();
}
