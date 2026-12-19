//! 后台 daemon 常驻系统状态栏 / 托盘图标（StatusNotifierItem）。
use crate::daemon;
use ksni::blocking::TrayMethods;
use std::{
    ffi::OsStr,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
};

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

// Fallback for panels that cannot resolve the desktop icon name. These PNGs
// come from the same SVG via gui/render-tray-icons.sh, without a runtime SVG dependency.
pub fn render_tray_icons() -> Vec<ksni::Icon> {
    let images: &[&[u8]] = &[
        include_bytes!("../../docs/images/tray/16.png"),
        include_bytes!("../../docs/images/tray/20.png"),
        include_bytes!("../../docs/images/tray/24.png"),
        include_bytes!("../../docs/images/tray/32.png"),
        include_bytes!("../../docs/images/tray/48.png"),
    ];
    images
        .iter()
        .filter_map(|bytes| decode_icon(bytes))
        .collect()
}

fn decode_icon(bytes: &[u8]) -> Option<ksni::Icon> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .ok()?;
    let mut data = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut data).ok()?;
    if frame.color_type != png::ColorType::Rgba || frame.bit_depth != png::BitDepth::Eight {
        return None;
    }
    // PNG stores straight RGBA. StatusNotifierItem needs network-order ARGB.
    for pixel in data.chunks_exact_mut(4) {
        pixel.rotate_right(1);
    }
    Some(ksni::Icon {
        width: frame.width as i32,
        height: frame.height as i32,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_sizes_preserve_transparency_and_argb_colors() {
        let icons = render_tray_icons();
        assert_eq!(icons.len(), 5);
        for (icon, expected) in icons.iter().zip([16_i32, 20, 24, 32, 48]) {
            assert_eq!(icon.width, expected);
            assert_eq!(icon.height, expected);
            assert_eq!(icon.data.len(), (expected * expected * 4) as usize);
            let pixels = icon.data.chunks_exact(4);
            assert_eq!(icon.data[0], 0);
            // The counter of the lowercase b is open, even on a 16px panel.
            let center = (expected * (expected / 2) + expected / 2) as usize;
            assert!(
                icon.data[center * 4] < 32,
                "counter obscured at {expected}px"
            );
            assert!(
                pixels
                    .clone()
                    .any(|p| p[0] == 255 && p[1] > 200 && p[2] < 70)
            );
            assert!(
                pixels
                    .clone()
                    .any(|p| p[0] == 255 && p[1] > 240 && p[2] > 90)
            );
            assert!(pixels.clone().any(|p| p[0] > 0 && p[0] < 255));
        }
    }
}
