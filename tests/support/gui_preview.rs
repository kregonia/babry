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
        let input = (!babry::clipboard::x11_session()).then(||Input::new((output.width, output.height)));
        Self { output, input, display:std::env::var("DISPLAY").unwrap_or_default() }
    }
    fn click(&self, p:(f64,f64)) {
        if let Some(input)=&self.input { input.click(p.0,p.1); } else {
            xdo(&self.display,&["mousemove",&p.0.round().to_string(),&p.1.round().to_string(),"click","1"]);pause(100);
        }
    }
    fn drag(&self, from:(f64,f64),to:(f64,f64)) {
        if let Some(input)=&self.input { input.drag(from,to,28); } else {
            xdo(&self.display,&["mousemove",&from.0.to_string(),&from.1.to_string(),"mousedown","1","mousemove",&to.0.to_string(),&to.1.to_string(),"mouseup","1"]);pause(100);
        }
    }
    fn scroll_down(&self,p:(f64,f64)) {
        if let Some(input)=&self.input {input.move_to(p.0,p.1);pause(50);for _ in 0..12 {input.scroll(1);pause(15);}}
        else {xdo(&self.display,&["mousemove",&p.0.round().to_string(),&p.1.round().to_string(),"click","--repeat","12","5"]);}
        pause(180);
    }
    fn key(&self,code:u32,name:&str,ctrl:bool) {
        if let Some(input)=&self.input { input.key(code,name,ctrl); } else {
            let key=if ctrl {format!("ctrl+{name}")}else{name.to_string()};xdo(&self.display,&["key",&key]);pause(100);
        }
    }
    fn shot(&self,path:&Path)->ShmImage{
        if self.input.is_some(){return screenshot(&self.output.name,path);}
        use x11rb::connection::Connection;
        let (conn,index)=babry::x11::connect().unwrap();let o=&self.output;
        let image=babry::x11::capture(&conn,conn.setup().roots[index].root,RectPx::new(o.x,o.y,o.width,o.height)).unwrap();
        export::save_png(path,&image,RectPx::new(0,0,image.width(),image.height()),&[],&mut Fonts::new()).unwrap();image
    }
}

/// 在截图中定位工作台（而不是假设所有窗口管理器都把它居中）。
fn preview_geometry(image:&ShmImage)->(f64,f64,f64,f64,f64){
    let mut min=(image.width(),image.height());let mut right=0;let mut bottom=0;let mut count=0;
    for y in 0..image.height(){for x in 0..image.width(){
        let [r,g,b,_]=image.rgba(x,y);
        if r.abs_diff(26)<=1 && g.abs_diff(34)<=1 && b.abs_diff(52)<=1 {min=(min.0.min(x),min.1.min(y));right=right.max(x);bottom=bottom.max(y);count+=1;}
    }}
    assert!(count>10000,"没有 GPUI 侧边栏；请使用专用的测试桌面并查看截图"); let scale=f64::from(right-min.0+1)/156.;let y=min.1+(45.*scale) as u32;
    let far=(right..image.width()).rev().find(|&x| image.rgba(x,y)[..3]==[244,246,251]).expect("没有工作台背景");
    (f64::from(min.0),f64::from(min.1),scale,f64::from(far-min.0+1)/scale,f64::from(bottom-min.1+1)/scale)
}

#[test]
#[ignore = "GPUI release binaries and dedicated interactive KDE/niri/X11 test desktop required"]
fn gpui_settings_capture_and_memory() {
    let (temp,dir)=directory("gpui-preview");let cfg=temp.path().join("config");
    let export_dir=temp.path().join("export");let file=cfg.join("babry/config.toml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let source=format!("# 保留用户注释\nsave_dir = '{}'\n[tools.pen]\ndefault = 4 # stroke\n",export_dir.display());std::fs::write(&file,&source).unwrap();
    let desk=PreviewDesk::new();let screen=(desk.output.width,desk.output.height);
    assert!(babry::daemon::send(&babry::daemon::Request::Status).unwrap().is_none(),"请使用没有运行预览后台的专用测试会话");
    let native=std::fs::canonicalize(binary()).unwrap();assert!(native.with_file_name("babry-gui").is_file(),"请先运行 gui/build.sh");
    use std::os::unix::process::CommandExt;
    let start=|arg:&str, group:i32|{
        let mut c=Command::new(&native);c.process_group(group).env("XDG_CONFIG_HOME",&cfg).env_remove("BABRY_SAVE_DIR").arg(arg).stdin(Stdio::null()).stdout(Stdio::null()).stderr(File::create(dir.join(format!("{}.log",arg.trim_start_matches('-')))).unwrap()); Editor(c.spawn().unwrap())
    };
    let mut daemon=start("--daemon",0);let group=daemon.0.id();let launch=|arg:&str|start(arg,group as i32);
    // 测试失败也只清理本次新建的进程组，不向真实桌面发送按键或信号。
    struct Cleanup(i32);impl Drop for Cleanup{fn drop(&mut self){unsafe {libc::kill(-self.0,libc::SIGTERM);}}}
    let _cleanup=Cleanup(group as i32); let meter=gui_memory::Meter::new(group);pause(300);
    let baseline=desk.shot(&dir.join("desktop.png"));meter.phase(gui_memory::PANEL);let mut gui=launch("--gui");pause(950);
    assert!(gui.0.try_wait().unwrap().is_none(),"工作台启动失败");
    let home=desk.shot(&dir.join("home.png"));let origin=preview_geometry(&home);println!("origin={origin:?}; output={:?}",desk.output);
    let ui=|x:f64,y:f64|((origin.0+x*origin.2)/f64::from(desk.output.scale),(origin.1+y*origin.2)/f64::from(desk.output.scale));
    let (w,h)=(origin.3,origin.4);
    let mut reopen=launch("--settings");reopen.wait();pause(150);desk.shot(&dir.join("general.png"));
    desk.click(ui(65.,232.));pause(180);desk.scroll_down(ui(w-95.,h-93.));let tools=desk.shot(&dir.join("tools.png"));
    // 视口高度随物理 DPI 限制。滚到底部后由三行调节按钮的实际像素定位第一行。
    let x=(origin.0+(w-44.)*origin.2) as u32;
    let mut runs=Vec::<(u32,u32)>::new();for y in (origin.1+80.*origin.2) as u32..(origin.1+(h-48.)*origin.2) as u32 {
        if tools.rgba(x,y)[..3]!=[247,248,252] {continue;}
        if let Some((_,end))=runs.last_mut() && *end+1==y {*end=y;}else{runs.push((y,y));}
    }
    let centers:Vec<_>=runs.into_iter().filter(|(a,b)|f64::from(b-a)>23.*origin.2).map(|(a,b)|(f64::from(a+b)/2.-origin.1)/origin.2).collect();
    let row=centers.windows(3).rev().find(|p|(p[2]-p[1]-40.).abs()<2. && (p[1]-p[0]-40.).abs()<2.).unwrap_or_else(||panic!("没有三行参数按钮: {centers:?}"))[0];
    // 4 → 10 px。Esc（以及外部截图请求）不能悄悄丢掉未保存的修改。
    for _ in 0..6 { desk.click(ui(w-54.,row)); }
    desk.key(1,"Escape",false);assert!(gui.0.try_wait().unwrap().is_none());
    let mut rejected=launch("--region");assert!(!rejected.0.wait().unwrap().success());
    assert_eq!(std::fs::read_to_string(&file).unwrap(),source);
    desk.key(31,"s",true);pause(150);
    let text=std::fs::read_to_string(&file).unwrap();assert!(text.contains("10 # stroke") && text.contains("# 保留用户注释"),"{text}");
    desk.shot(&dir.join("saved-settings.png"));desk.click(ui(65.,145.));pause(120);
    meter.phase(gui_memory::HANDOFF);desk.click(ui(w-95.,214.));gui.wait();
    let busy=||babry::daemon::send(&babry::daemon::Request::Status).unwrap().unwrap().message.contains("正在处理");
    pause(350);assert!(busy(),"按钮没有启动原生截图");
    meter.phase(gui_memory::EDITOR);let selection=native_ui::BoxF{x:0.,y:0.,width:screen.0 as f32,height:screen.1 as f32};
    let idle=native_ui::EditorUi{editing:true,..Default::default()};let bar=idle.toolbar(screen,selection);
    let pen=(0..bar.width as u32).map(|dx|(f64::from(bar.x)+f64::from(dx),f64::from(bar.y)+25.)).find(|&p|idle.hit(screen,selection,p)==Some(native_ui::Action::Tool(1))).unwrap();
    desk.click((pen.0+6.,pen.1));desk.drag((260.,280.),(620.,280.));pause(160);desk.shot(&dir.join("editor.png"));desk.key(31,"s",true);
    let wait_idle=||{let until=Instant::now()+Duration::from_secs(8);while busy(){assert!(Instant::now()<until,"编辑器没有退出");pause(30);}}; wait_idle();
    let out=std::fs::read_dir(&export_dir).unwrap().next().unwrap().unwrap().path();std::fs::copy(&out,dir.join("export.png")).unwrap();let png=ShmImage::read_png(&out).unwrap();assert_eq!((png.width(),png.height()),(baseline.width(),baseline.height()));
    let scale=f64::from(png.width())/f64::from(screen.0);let px=|x:f64|(x*scale).round() as u32;
    let thick=(px(240.)..px(320.)).filter(|&y|red(png.rgba(px(460.),y)) && !red(baseline.rgba(px(460.),y))).count();println!("导出笔迹宽度 {thick} 物理像素");assert!((thick as f64-10.*scale).abs()<=1.0);
    // 原工作台范围内逐点对比桌面背景，不能把 GPUI 窗口或标注工具栏导出。
    let mut mismatches=0;let mut total=0;
    for y in (origin.1 as u32..((origin.1+origin.2*(h-25.)) as u32).min(png.height())).step_by(6) {for x in (origin.0 as u32..((origin.0+origin.2*(w-25.)) as u32).min(png.width())).step_by(6){
        if (px(250.)..=px(630.)).contains(&x) && (px(270.)..=px(290.)).contains(&y) {continue;}
        let (a,b)=(baseline.rgba(x,y),png.rgba(x,y));mismatches+=usize::from((0..3).any(|i|a[i].abs_diff(b[i])>10));total+=1;
    }}println!("原工作台范围内与桌面不同：{mismatches}/{total}");assert!(total>1000 && mismatches*100<total);
    meter.phase(gui_memory::REGION);let mut panel=launch("--settings");pause(650);let mut hotkey=launch("--region");hotkey.wait();panel.wait();pause(350);assert!(busy(),"外部快捷键未启动区域截图");desk.drag((160.,150.),(720.,550.));desk.key(31,"s",true);wait_idle();
    let mut sizes=Vec::new();for path in std::fs::read_dir(&export_dir).unwrap(){let p=ShmImage::read_png(&path.unwrap().path()).unwrap();sizes.push((p.width(),p.height()));}assert!(sizes.iter().any(|&(w,h)|w.abs_diff(px(560.))<=2 && h.abs_diff(px(400.))<=2),"{sizes:?}");
    meter.phase(gui_memory::RETURNED);pause(500);
    let report=meter.finish();std::fs::write(dir.join("memory.json"),serde_json::to_string_pretty(&report).unwrap()).unwrap();
    let mut stop=launch("--stop-daemon");stop.wait();daemon.wait();
}
