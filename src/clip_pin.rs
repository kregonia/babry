//! 剪贴板贴图与无 Qt 纯 Rust 文本/HTML 转 PNG 卡片、图片通用加载工具。
use crate::{clipboard, font::Fonts, shm_image::ShmImage, x11};
use std::{
    fs::{self, OpenOptions},
    io::{BufWriter, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};
use tiny_skia::{
    Color, FillRule, GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point, Rect,
    SpreadMode, Transform,
};

static PIN_TMP_SEQ: AtomicU64 = AtomicU64::new(0);
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MAX_CARD_CHARS: usize = 16_000;

/// 准备好的贴图文件路径与清理标记；临时生成文件在贴图退出时自动删除。
#[derive(Clone, Debug)]
pub struct PreparedPin {
    pub path: PathBuf,
    pub delete_on_exit: bool,
}

/// 生成私有临时 PNG 文件路径（位于 `XDG_RUNTIME_DIR` 或临时目录）。
pub fn temp_png_path(prefix: &str) -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let seq = PIN_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    base.join(format!("{prefix}-{}-{seq}.png", std::process::id()))
}

pub fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| format!("无法创建临时贴图文件 {}: {error}", path.display()))?;
    file.write_all(bytes)
        .map_err(|error| format!("无法写入临时贴图文件 {}: {error}", path.display()))?;
    Ok(())
}

/// 读取任意常见图片文件并解码到 `ShmImage`：PNG 直接流式解码，其它格式按需调用系统工具转为 PNG。
pub fn load_image(path: &Path) -> Result<ShmImage, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("无法读取图片 {}: {error}", path.display()))?;
    if bytes.starts_with(PNG_MAGIC) {
        return ShmImage::read_png_bytes(&bytes);
    }
    let png_bytes = convert_image_bytes_to_png(&bytes)?;
    ShmImage::read_png_bytes(&png_bytes)
}

/// 读取剪贴板（Wayland / X11）并转为可直接贴图的 PNG 文件：
/// 优先顺序：`image/png` -> `text/uri-list` 图片文件 -> 其它 `image/*` -> `text/plain` -> `text/html`。
pub fn prepare_clipboard_pin(
    logical_screen: (u32, u32),
    scale: f32,
) -> Result<PreparedPin, String> {
    let backend = ClipboardReader::detect();
    let types = backend.list_types()?;
    if types.is_empty() {
        return Err("剪贴板为空，没有可贴图的内容".into());
    }

    if let Some(png_bytes) = pick_and_read_exact(&backend, &types, &["image/png"])? {
        // 先解码校验确实为有效 PNG。
        let _ = ShmImage::read_png_bytes(&png_bytes)?;
        let path = temp_png_path("babry-clip-pin");
        write_private_file(&path, &png_bytes)?;
        return Ok(PreparedPin {
            path,
            delete_on_exit: true,
        });
    }

    if let Some(uri_bytes) = pick_and_read_exact(&backend, &types, &["text/uri-list"])? {
        let uri_text = String::from_utf8_lossy(&uri_bytes);
        if let Some(prepared) = try_pin_from_uri_list(&uri_text)? {
            return Ok(prepared);
        }
    }

    if let Some(mime) = types.iter().find(|t| t.starts_with("image/"))
        && let Some(raw) = backend.read_type(mime)?
    {
        let png_bytes = convert_image_bytes_to_png(&raw)?;
        let _ = ShmImage::read_png_bytes(&png_bytes)?;
        let path = temp_png_path("babry-clip-pin");
        write_private_file(&path, &png_bytes)?;
        return Ok(PreparedPin {
            path,
            delete_on_exit: true,
        });
    }

    if let Some(text) = read_plain_text(&backend, &types)? {
        let png_bytes = render_text_card_png(&text, logical_screen, scale)?;
        let path = temp_png_path("babry-clip-pin");
        write_private_file(&path, &png_bytes)?;
        return Ok(PreparedPin {
            path,
            delete_on_exit: true,
        });
    }

    if let Some(html_bytes) = pick_and_read_prefix(&backend, &types, "text/html")? {
        let raw_html = String::from_utf8_lossy(&html_bytes);
        let text = html_to_plain_text(&raw_html);
        if !text.trim().is_empty() {
            let png_bytes = render_text_card_png(&text, logical_screen, scale)?;
            let path = temp_png_path("babry-clip-pin");
            write_private_file(&path, &png_bytes)?;
            return Ok(PreparedPin {
                path,
                delete_on_exit: true,
            });
        }
    }

    Err("剪贴板中没有可贴图的图片或文本".into())
}

enum ClipboardReader {
    Wayland,
    X11,
}

impl ClipboardReader {
    fn detect() -> Self {
        if clipboard::x11_session() {
            Self::X11
        } else {
            Self::Wayland
        }
    }

    fn list_types(&self) -> Result<Vec<String>, String> {
        match self {
            Self::X11 => x11::read_clipboard_targets(),
            Self::Wayland => {
                let output = Command::new("wl-paste")
                    .arg("--list-types")
                    .stdin(Stdio::null())
                    .output()
                    .map_err(|error| {
                        format!("无法启动 wl-paste（请确认已安装 wl-clipboard）: {error}")
                    })?;
                if !output.status.success() {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    if stderr.contains("No selection") || stderr.contains("Nothing is copied") {
                        return Ok(Vec::new());
                    }
                    return Ok(Vec::new());
                }
                Ok(String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(ToOwned::to_owned)
                    .collect())
            }
        }
    }

    fn read_type(&self, mime: &str) -> Result<Option<Vec<u8>>, String> {
        match self {
            Self::X11 => x11::read_clipboard_bytes(mime),
            Self::Wayland => {
                let output = Command::new("wl-paste")
                    .args(["--no-newline", "--type", mime])
                    .stdin(Stdio::null())
                    .output()
                    .map_err(|error| format!("无法启动 wl-paste: {error}"))?;
                if !output.status.success() {
                    return Ok(None);
                }
                Ok(Some(output.stdout))
            }
        }
    }
}

fn pick_and_read_exact(
    reader: &ClipboardReader,
    available: &[String],
    candidates: &[&str],
) -> Result<Option<Vec<u8>>, String> {
    for want in candidates {
        if let Some(found) = available.iter().find(|t| t.eq_ignore_ascii_case(want))
            && let Some(bytes) = reader.read_type(found)?
            && !bytes.is_empty()
        {
            return Ok(Some(bytes));
        }
    }
    Ok(None)
}

fn pick_and_read_prefix(
    reader: &ClipboardReader,
    available: &[String],
    prefix: &str,
) -> Result<Option<Vec<u8>>, String> {
    if let Some(found) = available
        .iter()
        .find(|t| t.len() >= prefix.len() && t[..prefix.len()].eq_ignore_ascii_case(prefix))
    {
        return reader.read_type(found);
    }
    Ok(None)
}

fn read_plain_text(
    reader: &ClipboardReader,
    available: &[String],
) -> Result<Option<String>, String> {
    let preferred = [
        "text/plain;charset=utf-8",
        "UTF8_STRING",
        "text/plain",
        "TEXT",
        "STRING",
    ];
    if let Some(bytes) = pick_and_read_exact(reader, available, &preferred)? {
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if !text.trim().is_empty() {
            return Ok(Some(text));
        }
    }
    if let Some(found) = available
        .iter()
        .find(|t| t.to_ascii_lowercase().starts_with("text/plain"))
        && let Some(bytes) = reader.read_type(found)?
    {
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if !text.trim().is_empty() {
            return Ok(Some(text));
        }
    }
    Ok(None)
}

fn try_pin_from_uri_list(uri_list: &str) -> Result<Option<PreparedPin>, String> {
    for line in uri_list.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some(path) = decode_file_uri(trimmed) else {
            continue;
        };
        if !path.is_file() {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if bytes.starts_with(PNG_MAGIC) && ShmImage::read_png_bytes(&bytes).is_ok() {
            return Ok(Some(PreparedPin {
                path,
                delete_on_exit: false,
            }));
        }
        if let Ok(png_bytes) = convert_image_bytes_to_png(&bytes)
            && ShmImage::read_png_bytes(&png_bytes).is_ok()
        {
            let tmp = temp_png_path("babry-clip-pin");
            write_private_file(&tmp, &png_bytes)?;
            return Ok(Some(PreparedPin {
                path: tmp,
                delete_on_exit: true,
            }));
        }
    }
    Ok(None)
}

/// 将 `file://` URI 还原为本地路径（支持 UTF-8 百分号编码与 CRLF 清理）。
pub fn decode_file_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.trim().strip_prefix("file://")?;
    let path_str = if rest.starts_with('/') {
        rest
    } else {
        let after_host = rest.strip_prefix("localhost/")?;
        // 还原前导 `/`
        return decode_percent_path(&format!("/{after_host}"));
    };
    decode_percent_path(path_str)
}

fn decode_percent_path(raw: &str) -> Option<PathBuf> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Some(PathBuf::from(std::ffi::OsString::from_vec(out)))
    }
}

/// 不依赖浏览器或 Qt 将非 PNG 图片字节转换为 PNG（可选调用本机 ImageMagick / ffmpeg）。
fn convert_image_bytes_to_png(bytes: &[u8]) -> Result<Vec<u8>, String> {
    for (program, args) in [
        ("magick", ["-", "png:-"].as_slice()),
        ("convert", ["-", "png:-"].as_slice()),
        (
            "ffmpeg",
            [
                "-v",
                "error",
                "-i",
                "pipe:0",
                "-frames:v",
                "1",
                "-f",
                "image2pipe",
                "-vcodec",
                "png",
                "pipe:1",
            ]
            .as_slice(),
        ),
    ] {
        let Ok(mut child) = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        else {
            continue;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(bytes);
        }
        let Ok(output) = child.wait_with_output() else {
            continue;
        };
        if output.status.success() && output.stdout.starts_with(PNG_MAGIC) {
            return Ok(output.stdout);
        }
    }
    Err("无法解码非 PNG 图片（可安装 imagemagick 或 ffmpeg 支持更多图片格式）".into())
}

/// 轻量级 HTML 文本提取与实体解码（无外部依赖）。
pub fn html_to_plain_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_CARD_CHARS));
    let bytes = raw.as_bytes();
    let mut i = 0;
    let mut skip_depth = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let Some(end) = raw[i..].find('>') else {
                break;
            };
            let tag = raw[i + 1..i + end].trim();
            let lower = tag.to_ascii_lowercase();
            let name = lower
                .trim_start_matches('/')
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or("");
            let is_closing = lower.starts_with('/');
            if matches!(name, "script" | "style" | "head") {
                if is_closing {
                    skip_depth = skip_depth.saturating_sub(1);
                } else if !lower.ends_with('/') {
                    skip_depth += 1;
                }
            } else if skip_depth == 0
                && (name == "br"
                    || (is_closing
                        && matches!(
                            name,
                            "p" | "div"
                                | "li"
                                | "tr"
                                | "pre"
                                | "h1"
                                | "h2"
                                | "h3"
                                | "h4"
                                | "h5"
                                | "h6"
                        )))
                && !out.ends_with('\n')
                && !out.is_empty()
            {
                out.push('\n');
            }
            i += end + 1;
            continue;
        }
        if skip_depth > 0 {
            if let Some(next_tag) = raw[i..].find('<') {
                i += next_tag;
                continue;
            }
            break;
        }
        if bytes[i] == b'&'
            && let Some(semi) = raw[i..].find(';')
            && semi <= 12
        {
            let entity = &raw[i + 1..i + semi];
            if let Some(decoded) = decode_html_entity(entity) {
                out.push(decoded);
                i += semi + 1;
                continue;
            }
        }
        let ch = raw[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn decode_html_entity(entity: &str) -> Option<char> {
    match entity {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        s if s.starts_with("#x") || s.starts_with("#X") => u32::from_str_radix(&s[2..], 16)
            .ok()
            .and_then(char::from_u32),
        s if s.starts_with('#') => s[1..].parse::<u32>().ok().and_then(char::from_u32),
        _ => None,
    }
}

/// 纯 Rust 渲染文本贴图卡片为 PNG（无需 Qt / WebEngine）。
pub fn render_text_card_png(
    raw_text: &str,
    logical_screen: (u32, u32),
    scale: f32,
) -> Result<Vec<u8>, String> {
    let scale = scale.clamp(1.0, 4.0);
    let normalized = normalize_card_text(raw_text);
    if normalized.is_empty() {
        return Err("剪贴板文本为空，无法生成贴图".into());
    }

    let mut fonts = Fonts::new();
    let max_text_logical = (logical_screen.0.max(400) as f32 * 0.68).clamp(280.0, 920.0);
    let max_h_logical = (logical_screen.1.max(300) as f32 * 0.82).clamp(240.0, 1600.0);
    let font_size = 15.0 * scale;
    let pad_x = 18.0 * scale;
    let pad_y = 14.0 * scale;
    let wrap_px = max_text_logical * scale;

    let (measured_w, measured_h, _, _) = fonts.measure(&normalized, font_size, wrap_px);
    let card_w = (measured_w.max(font_size * 2.0) + pad_x * 2.0)
        .ceil()
        .clamp((80.0 * scale).ceil(), (wrap_px + pad_x * 2.0).ceil()) as u32;
    let card_h = (measured_h + pad_y * 2.0)
        .ceil()
        .clamp((44.0 * scale).ceil(), (max_h_logical * scale).ceil()) as u32;

    let mut pixmap = Pixmap::new(card_w, card_h).ok_or("文本卡片尺寸无效")?;
    let rect = Rect::from_xywh(0.0, 0.0, card_w as f32, card_h as f32).ok_or("矩形无效")?;
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(0.0, card_h as f32),
        vec![
            GradientStop::new(0.0, Color::from_rgba8(34, 40, 52, 255)),
            GradientStop::new(1.0, Color::from_rgba8(24, 29, 39, 255)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        pixmap.fill_rect(
            rect,
            &Paint {
                shader,
                ..Paint::default()
            },
            Transform::identity(),
            None,
        );
    }

    // 顶部极细高光，贴近原生磨砂/深色卡片质感（最外圈由 Pin 窗口绘 1px 边框）。
    if let Some(rim) = Rect::from_xywh(1.0, 1.0, (card_w.saturating_sub(2)) as f32, scale.max(1.0))
    {
        let mut paint = Paint::default();
        paint.set_color_rgba8(255, 255, 255, 26);
        pixmap.fill_rect(rim, &paint, Transform::identity(), None);
    }

    // 裁剪文本防止超长多行溢出底部内边距。
    let clip_rect = Rect::from_xywh(
        pad_x,
        pad_y,
        (card_w as f32 - pad_x * 2.0).max(1.0),
        (card_h as f32 - pad_y * 2.0).max(1.0),
    );
    let mut text_paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    text_paint.set_color_rgba8(234, 240, 249, 255);
    let clip = clip_rect.and_then(|r| {
        let mut pb = PathBuilder::new();
        pb.push_rect(r);
        pb.finish()
    });
    if let Some(clip_path) = clip {
        let mut mask = tiny_skia::Mask::new(card_w, card_h).ok_or("创建裁剪掩码失败")?;
        mask.fill_path(&clip_path, FillRule::Winding, true, Transform::identity());
        fonts.text(&normalized, pad_x, pad_y, font_size, wrap_px, |path| {
            pixmap.fill_path(
                path,
                &text_paint,
                FillRule::Winding,
                Transform::identity(),
                Some(&mask),
            );
        });
    } else {
        fonts.text(&normalized, pad_x, pad_y, font_size, wrap_px, |path| {
            pixmap.fill_path(
                path,
                &text_paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        });
    }

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(BufWriter::new(&mut out), card_w, card_h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|error| format!("写入文本 PNG 头部失败: {error}"))?;
        writer
            .write_image_data(pixmap.data())
            .map_err(|error| format!("写入文本 PNG 像素失败: {error}"))?;
    }
    Ok(out)
}

fn normalize_card_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(MAX_CARD_CHARS));
    let mut count = 0usize;
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if count >= MAX_CARD_CHARS {
            out.push_str("\n…（内容过长已截断）");
            break;
        }
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
                count += 1;
            }
            '\t' => {
                out.push_str("    ");
                count += 4;
            }
            '\n' => {
                out.push('\n');
                count += 1;
            }
            c if c.is_control() => {}
            c => {
                out.push(c);
                count += 1;
            }
        }
    }
    out.trim_matches('\n').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_file_uris_with_utf8_and_percent_escapes() {
        assert_eq!(
            decode_file_uri("file:///home/user/My%20Shots/%E6%88%AA%E5%9B%BE.png\r\n"),
            Some(PathBuf::from("/home/user/My Shots/截图.png"))
        );
        assert_eq!(
            decode_file_uri("file://localhost/tmp/a%2Bb.png"),
            Some(PathBuf::from("/tmp/a+b.png"))
        );
        assert_eq!(decode_file_uri("https://example.com/a.png"), None);
    }

    #[test]
    fn strips_html_tags_and_decodes_entities() {
        let html = "<html><head><style>body{color:red}</style></head><body><p>Hello &amp; <b>Rust</b></p><p>Line &lt;2&gt; &#65;&#x42;</p></body></html>";
        let plain = html_to_plain_text(html);
        assert_eq!(plain.trim(), "Hello & Rust\nLine <2> AB");
    }

    #[test]
    fn renders_text_card_into_valid_png() {
        let png = render_text_card_png(
            "fn main() {\n\tprintln!(\"Hello Babry\");\n}",
            (1920, 1080),
            1.25,
        )
        .unwrap();
        assert!(png.starts_with(PNG_MAGIC));
        let shm = ShmImage::read_png_bytes(&png).unwrap();
        assert!(shm.width() >= 100 && shm.height() >= 40);
    }
}
