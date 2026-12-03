//! 单色图标内嵌于 GUI，交给 GPUI 的遮罩图集按 DPI 缓存；不加载图标字体或主题包。
use gpui::{AssetSource, SharedString, Svg, prelude::*, px, rgb, svg};
use std::borrow::Cow;

pub struct Assets;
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
                let source = match path {
                    $(stringify!($name) => concat!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"#, $body, "</svg>"),)+
                    _ => return Ok(None),
                };
                Ok(Some(Cow::Borrowed(source.as_bytes())))
            }
            fn list(&self, prefix:&str) -> gpui::Result<Vec<SharedString>> {
                Ok([$(stringify!($name)),+].into_iter().filter(|k|k.starts_with(prefix)).map(Into::into).collect())
            }
        }
    }
}
// 同一 24 单位网格、圆角线端；避免依赖平台是否装有某个 Unicode 图形字。
symbols! {
    Capture => r#"<path d="M8 3H5a2 2 0 0 0-2 2v3m13-5h3a2 2 0 0 1 2 2v3M3 16v3a2 2 0 0 0 2 2h3m8 0h3a2 2 0 0 0 2-2v-3"/><circle cx="12" cy="12" r="3.4"/>"#,
    Settings => r#"<path d="M4 7h6m4 0h6M4 17h10m4 0h2"/><circle cx="12" cy="7" r="2.4"/><circle cx="16" cy="17" r="2.4"/>"#,
    Pencil => r#"<path d="m4 20 1-5 11-11a2.1 2.1 0 0 1 3 0l1 1a2.1 2.1 0 0 1 0 3L9 19l-5 1Zm10-14 4 4M5 15l4 4"/>"#,
    Display => r#"<rect x="2.5" y="4" width="19" height="13" rx="2.8"/><path d="M12 17v3m-4 1h8"/>"#,
    Picture => r#"<rect x="3" y="3" width="18" height="18" rx="3"/><circle cx="8.5" cy="8.5" r="1.4"/><path d="m3.8 17 5.1-5.2 3 3.1 3.7-4 5.4 5.4"/>"#,
    Paste => r#"<path d="M8 5H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h5m5-16h1a2 2 0 0 1 2 2v2"/><rect x="8" y="3" width="8" height="4" rx="1.6"/><rect x="12" y="12" width="9" height="9" rx="2"/>"#,
    Chevron => r#"<path d="m9 6 6 6-6 6"/>"#,
    Down => r#"<path d="m6 9 6 6 6-6"/>"#,
    Up => r#"<path d="m6 15 6-6 6 6"/>"#,
    Close => r#"<path d="m6.5 6.5 11 11m0-11-11 11"/>"#,
    Plus => r#"<path d="M5 12h14m-7-7v14"/>"#,
    Minus => r#"<path d="M5 12h14"/>"#,
    Mark => r#"<path d="M9 3H6a3 3 0 0 0-3 3v3m12-6h3a3 3 0 0 1 3 3v1M3 15v3a3 3 0 0 0 3 3h2m13-6v3a3 3 0 0 1-3 3h-2M6 16l4.6-5 3 3 3.5-4 2 2.4"/><circle cx="8" cy="7.5" r="1" fill="black" stroke="none"/>"#,
    Reload => r#"<path d="M20 11a8 8 0 1 0-2.3 6.5M20 4v6h-6"/>"#,
}
