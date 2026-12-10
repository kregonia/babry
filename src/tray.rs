//! 后台 daemon 常驻系统状态栏 / 托盘图标（StatusNotifierItem）。
use crate::daemon;
use ksni::blocking::TrayMethods;
use std::{
    ffi::OsStr,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

#[derive(Clone)]
pub struct TrayHandle(ksni::blocking::Handle<BabryTray>);

impl TrayHandle {
    pub fn set_busy(&self, busy: bool) {
        self.0.update(|tray| tray.busy = busy);
    }

    pub fn shutdown(self) {
        self.0.shutdown().wait();
    }
}

struct BabryTray {
    exe: PathBuf,
    busy: bool,
    icons: Vec<ksni::Icon>,
}

impl BabryTray {
    fn new(exe: PathBuf) -> Self {
        Self {
            exe,
            busy: false,
            icons: render_tray_icons(),
        }
    }

    fn spawn_cli(&self, arg: &str) {
        let _ = Command::new(&self.exe)
            .arg(arg)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

impl ksni::Tray for BabryTray {
    fn id(&self) -> String {
        crate::desktop::APP_ID.into()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn title(&self) -> String {
        "Babry".into()
    }

    fn icon_name(&self) -> String {
        crate::desktop::APP_ID.into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icons.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Babry".into(),
            description: if self.busy {
                "正在处理截图…".into()
            } else {
                "Babry 截图后台运行中（点击开始区域截图）".into()
            },
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        if !self.busy {
            self.spawn_cli("--region");
        }
    }

    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        self.spawn_cli("--gui");
    }

    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        true
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        vec![
            StandardItem {
                label: "区域截图".into(),
                enabled: !self.busy,
                activate: Box::new(|this: &mut Self| this.spawn_cli("--region")),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "全屏截图".into(),
                enabled: !self.busy,
                activate: Box::new(|this: &mut Self| this.spawn_cli("--screen")),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "剪贴板贴图".into(),
                activate: Box::new(|this: &mut Self| this.spawn_cli("--pin-clipboard")),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "打开工作台".into(),
                activate: Box::new(|this: &mut Self| this.spawn_cli("--gui")),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "偏好设置".into(),
                activate: Box::new(|this: &mut Self| this.spawn_cli("--settings")),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "退出后台".into(),
                activate: Box::new(|_: &mut Self| {
                    thread::spawn(|| {
                        let _ = daemon::send(&daemon::Request::Stop);
                    });
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub fn spawn(exe: PathBuf) -> Option<TrayHandle> {
    if std::env::var_os("BABRY_NO_TRAY").as_deref() == Some(OsStr::new("1")) {
        return None;
    }
    match BabryTray::new(exe).assume_sni_available(true).spawn() {
        Ok(handle) => Some(TrayHandle(handle)),
        Err(error) => {
            if std::env::var_os("BABRY_TRACE").is_some() {
                eprintln!("babry: 无法注册状态栏图标: {error}");
            }
            None
        }
    }
}

pub fn render_tray_icons() -> Vec<ksni::Icon> {
    [24_u32, 32_u32]
        .into_iter()
        .filter_map(render_icon_size)
        .collect()
}

fn render_icon_size(size: u32) -> Option<ksni::Icon> {
    let mut pixmap = Pixmap::new(size, size)?;
    let s = size as f32 / 24.0;
    let t = Transform::from_scale(s, s);

    let fill_rounded = |pm: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, rgba: [u8; 4]| {
        if let Some(path) = rounded_rect(x, y, w, h, r) {
            let mut p = Paint::default();
            p.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
            p.anti_alias = true;
            pm.fill_path(&path, &p, FillRule::Winding, t, None);
        }
    };

    // 深蓝灰圆角底板 + 浅蓝取景框
    fill_rounded(&mut pixmap, 1.5, 1.5, 21.0, 21.0, 6.0, [24, 33, 50, 248]);
    if let Some(border) = rounded_rect(1.5, 1.5, 21.0, 21.0, 6.0) {
        let mut p = Paint::default();
        p.set_color_rgba8(140, 200, 255, 160);
        p.anti_alias = true;
        pixmap.stroke_path(
            &border,
            &p,
            &Stroke {
                width: 1.0,
                ..Stroke::default()
            },
            t,
            None,
        );
    }

    // 浅蓝选区框
    if let Some(rect) = Rect::from_xywh(5.5, 6.0, 13.0, 11.5) {
        let path = PathBuilder::from_rect(rect);
        let mut fill_p = Paint::default();
        fill_p.set_color_rgba8(140, 200, 255, 36);
        pixmap.fill_path(&path, &fill_p, FillRule::Winding, t, None);

        let mut stroke_p = Paint::default();
        stroke_p.set_color_rgba8(140, 200, 255, 255);
        stroke_p.anti_alias = true;
        pixmap.stroke_path(
            &path,
            &stroke_p,
            &Stroke {
                width: 1.5,
                ..Stroke::default()
            },
            t,
            None,
        );
    }

    // 四角白色小方块
    for (cx, cy) in [(5.5, 6.0), (18.5, 6.0), (5.5, 17.5), (18.5, 17.5)] {
        fill_rounded(
            &mut pixmap,
            cx - 1.5,
            cy - 1.5,
            3.0,
            3.0,
            0.7,
            [255, 255, 255, 255],
        );
    }

    // 粉色高光点缀与薄荷绿运行状态点
    if let Some(circle) = PathBuilder::from_circle(14.5, 9.6, 1.7) {
        let mut p = Paint::default();
        p.set_color_rgba8(247, 168, 200, 255);
        p.anti_alias = true;
        pixmap.fill_path(&circle, &p, FillRule::Winding, t, None);
    }
    if let Some(dot) = PathBuilder::from_circle(17.8, 17.8, 2.5) {
        let mut p = Paint::default();
        p.set_color_rgba8(140, 230, 184, 255);
        p.anti_alias = true;
        pixmap.fill_path(&dot, &p, FillRule::Winding, t, None);
    }

    // tiny-skia 为预乘 RGBA，SNI icon_pixmap 要求大端非预乘 ARGB32。
    let raw = pixmap.data();
    let mut argb = Vec::with_capacity(raw.len());
    for px in raw.chunks_exact(4) {
        let a = px[3];
        if a == 0 {
            argb.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            argb.extend_from_slice(&[255, px[0], px[1], px[2]]);
        } else {
            let r = ((u16::from(px[0]) * 255) / u16::from(a)).min(255) as u8;
            let g = ((u16::from(px[1]) * 255) / u16::from(a)).min(255) as u8;
            let b = ((u16::from(px[2]) * 255) / u16::from(a)).min(255) as u8;
            argb.extend_from_slice(&[a, r, g, b]);
        }
    }

    Some(ksni::Icon {
        width: size as i32,
        height: size as i32,
        data: argb,
    })
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let k = r * 0.552_284_8;
    let (right, bottom) = (x + w, y + h);
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(right - r, y);
    p.cubic_to(right - r + k, y, right, y + r - k, right, y + r);
    p.line_to(right, bottom - r);
    p.cubic_to(
        right,
        bottom - r + k,
        right - r + k,
        bottom,
        right - r,
        bottom,
    );
    p.line_to(x + r, bottom);
    p.cubic_to(x + r - k, bottom, x, bottom - r + k, x, bottom - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    p.close();
    p.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_valid_24_and_32_argb32_tray_icons() {
        let icons = render_tray_icons();
        assert_eq!(icons.len(), 2);
        for (icon, expected) in icons.iter().zip([24_i32, 32_i32]) {
            assert_eq!(icon.width, expected);
            assert_eq!(icon.height, expected);
            assert_eq!(icon.data.len(), (expected * expected * 4) as usize);
            assert!(icon.data.chunks_exact(4).any(|px| px[0] > 0));
        }
    }
}
