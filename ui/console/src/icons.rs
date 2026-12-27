//! 单色图标内嵌于 GUI，交给 GPUI 的遮罩图集按 DPI 缓存；不加载图标字体或主题包。
use gpui::{AssetSource, SharedString, Svg, prelude::*, px, rgb, svg};
use std::borrow::Cow;

pub struct Assets;

pub const LOGO: &str = "babry.png";
macro_rules! symbols {
    ($( $name:ident => $body:literal ),+ $(,)?) => {
        #[derive(Copy, Clone)]
        pub enum Icon { $($name),+ }
        impl Icon {
            pub fn draw(self, side: f32, color: u32) -> Svg {
                let path = match self { $(Self::$name => stringify!($name)),+ };
                svg().path(path).size(px(side)).flex_none().text_color(rgb(color))
            }
        }
        impl AssetSource for Assets {
            fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static,[u8]>>> {
                if path == LOGO {
                    return Ok(Some(Cow::Borrowed(include_bytes!("../../../docs/images/tray/24.png"))));
                }
                let source = match path {
                    $(stringify!($name) => concat!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"#, $body, "</svg>"),)+
                    _ => return Ok(None),
                };
                Ok(Some(Cow::Borrowed(source.as_bytes())))
            }
            fn list(&self, prefix:&str) -> gpui::Result<Vec<SharedString>> {
                Ok([LOGO, $(stringify!($name)),+].into_iter().filter(|k|k.starts_with(prefix)).map(Into::into).collect())
            }
        }
    }
}
// 同一 24 单位网格、圆角线端；避免依赖平台是否装有某个 Unicode 图形字。
symbols! {
    Capture => r#"<path d="M8 3H5a2 2 0 0 0-2 2v3m13-5h3a2 2 0 0 1 2 2v3M3 16v3a2 2 0 0 0 2 2h3m8 0h3a2 2 0 0 0 2-2v-3"/><rect x="7.5" y="7.5" width="9" height="9" rx="1.5"/>"#,
    Settings => r#"<path d="M4 7h6m4 0h6M4 17h10m4 0h2"/><circle cx="12" cy="7" r="2.4"/><circle cx="16" cy="17" r="2.4"/>"#,
    Pencil => r#"<path d="m4 20 1-5 11-11a2.1 2.1 0 0 1 3 0l1 1a2.1 2.1 0 0 1 0 3L9 19l-5 1Zm10-14 4 4M5 15l4 4"/>"#,
    Display => r#"<rect x="2.5" y="4" width="19" height="13" rx="2.8"/><path d="M12 17v3m-4 1h8"/>"#,
    Picture => r#"<rect x="3" y="3" width="18" height="18" rx="3"/><circle cx="8.5" cy="8.5" r="1.4"/><path d="m3.8 17 5.1-5.2 3 3.1 3.7-4 5.4 5.4"/>"#,
    Paste => r#"<path d="M8 5H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h5m5-16h1a2 2 0 0 1 2 2v2"/><rect x="8" y="3" width="8" height="4" rx="1.6"/><rect x="12" y="12" width="9" height="9" rx="2"/>"#,
    Chevron => r#"<path d="m9 6 6 6-6 6"/>"#,
    Sun => r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5"/>"#,
    Folder => r#"<path d="M3 7V5h7l2 3h9v11H3zM3 10h18"/>"#,
    Ocr => r#"<path d="M4.5 8.5V6.2a1.7 1.7 0 0 1 1.7-1.7h2.3M15.5 4.5h2.3a1.7 1.7 0 0 1 1.7 1.7v2.3M19.5 15.5v2.3a1.7 1.7 0 0 1-1.7 1.7h-2.3M8.5 19.5H6.2a1.7 1.7 0 0 1-1.7-1.7v-2.3M8.2 9.2h7.6M8.2 12.2h7.6M8.2 15.2h5.2"/>"#,
    Translate => r#"<path d="M4 6h9M8.5 4v2M6 6c.4 3.4 2.4 6.2 5.4 8M11 6c-.8 3.6-3.2 6.8-6.8 8.6"/><path d="M13.5 19.5 16.8 11l3.2 8.5M14.7 16.5h4.2"/>"#,
    Highlighter => r#"<path d="m4 16 11-12 5 5L9 20H4zM9 12l5 5M3 21h8"/>"#,
    Eraser => r#"<path d="m4 13 9-10 8 8-9 10H9l-5-5zM7 10l8 8"/>"#,
    Rectangle => r#"<rect x="2" y="6" width="20" height="12" rx="2"/>"#,
    Square => r#"<rect x="4" y="4" width="16" height="16" rx="2"/>"#,
    Circle => r#"<circle cx="12" cy="12" r="8.5"/>"#,
    Line => r#"<path d="m4 20 16-16"/>"#,
    Arrow => r#"<path d="M6 18 18 6M10.5 6H18v7.5"/>"#,
    Type => r#"<path d="M4 7V4h16v3M12 5v15m-4 0h8"/>"#,
    Number => r#"<path d="M11 6h10m-10 6h10m-10 6h10"/><circle cx="4" cy="6" r="1"/><circle cx="4" cy="12" r="1"/><circle cx="4" cy="18" r="1"/>"#,
    Mosaic => r#"<circle cx="8.6" cy="5.2" r=".85" fill="black" stroke="none"/><circle cx="12" cy="5.2" r=".9" fill="black" stroke="none"/><circle cx="15.4" cy="5.2" r=".85" fill="black" stroke="none"/><circle cx="5.2" cy="8.6" r=".85" fill="black" stroke="none"/><circle cx="8.6" cy="8.6" r="1.05" fill="black" stroke="none"/><circle cx="12" cy="8.6" r="1.15" fill="black" stroke="none"/><circle cx="15.4" cy="8.6" r="1.05" fill="black" stroke="none"/><circle cx="18.8" cy="8.6" r=".85" fill="black" stroke="none"/><circle cx="5.2" cy="12" r=".9" fill="black" stroke="none"/><circle cx="8.6" cy="12" r="1.15" fill="black" stroke="none"/><circle cx="12" cy="12" r="1.25" fill="black" stroke="none"/><circle cx="15.4" cy="12" r="1.15" fill="black" stroke="none"/><circle cx="18.8" cy="12" r=".9" fill="black" stroke="none"/><circle cx="5.2" cy="15.4" r=".85" fill="black" stroke="none"/><circle cx="8.6" cy="15.4" r="1.05" fill="black" stroke="none"/><circle cx="12" cy="15.4" r="1.15" fill="black" stroke="none"/><circle cx="15.4" cy="15.4" r="1.05" fill="black" stroke="none"/><circle cx="18.8" cy="15.4" r=".85" fill="black" stroke="none"/><circle cx="8.6" cy="18.8" r=".85" fill="black" stroke="none"/><circle cx="12" cy="18.8" r=".9" fill="black" stroke="none"/><circle cx="15.4" cy="18.8" r=".85" fill="black" stroke="none"/>"#,
    Blur => r#"<path d="M12 3s-7 7-7 12a7 7 0 0 0 14 0c0-5-7-12-7-12zM9 15a3 3 0 0 0 3 3"/>"#,
    Level => r#"<circle cx="12" cy="12" r="8.5"/><path d="M12 3.5v17a8.5 8.5 0 0 0 0-17z" fill="black"/>"#,
    Close => r#"<path d="m6.5 6.5 11 11m0-11-11 11"/>"#,
    Plus => r#"<path d="M5 12h14m-7-7v14"/>"#,
    Minus => r#"<path d="M5 12h14"/>"#,
    Reload => r#"<path d="M20 11a8 8 0 1 0-2.3 6.5M20 4v6h-6"/>"#,
}
