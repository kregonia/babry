//! 选区导出：按条带合成截图与标注，支持 PNG（流式编码）、JXL 与 JPG。
//!
//! 峰值内存只与选区宽度乘以条带高度有关，不再为导出复制整张选区图像。
use crate::{
    config::ImageFormat,
    core::RectPx,
    font::Fonts,
    marks::{self, Mark},
    shm_image::ShmImage,
};
use std::{
    fs::File,
    io::{BufWriter, ErrorKind, Write},
    path::{Path, PathBuf},
    process::{ChildStdin, Command, Stdio},
};
use tiny_skia::{Pixmap, PixmapPaint, Transform};

const BAND_ROWS: u32 = 64;

/// 把选区编码为 RGBA PNG 写入任意输出流。
pub fn encode_png<W: Write>(
    output: W,
    source: &ShmImage,
    selection: RectPx,
    marks: &[Mark],
    fonts: &mut Fonts,
) -> Result<(), String> {
    encode_with_compression(
        output,
        source,
        selection,
        marks,
        fonts,
        png::Compression::Fast,
    )
}

fn render_band(
    source: &ShmImage,
    rect: RectPx,
    band_y: u32,
    rows: u32,
    marks: &[Mark],
    fonts: &mut Fonts,
) -> Result<Pixmap, String> {
    let row = rect.width as usize * 4;
    let mut base = Pixmap::new(rect.width, rows).ok_or("导出条带尺寸无效")?;
    let top = rect.y + band_y as i32;
    for (y, line) in base.data_mut().chunks_exact_mut(row).enumerate() {
        source.read_row(rect.x, top + y as i32, line);
    }
    let band = RectPx::new(rect.x, top, rect.width, rows);
    if marks.iter().any(|mark| {
        mark.bounds()
            .and_then(|b| marks::intersect(b, band))
            .is_some()
    }) {
        let mut layer = Pixmap::new(rect.width, rows).ok_or("导出图层尺寸无效")?;
        marks::render_layer(&mut layer.as_mut(), (rect.x, top), marks, source, fonts)?;
        base.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    Ok(base)
}

fn unpremultiply_rgba(data: &mut [u8]) {
    for pixel in data.chunks_exact_mut(4) {
        let a = u16::from(pixel[3]);
        if a > 0 && a < 255 {
            pixel[0] = ((u16::from(pixel[0]) * 255 + a / 2) / a).min(255) as u8;
            pixel[1] = ((u16::from(pixel[1]) * 255 + a / 2) / a).min(255) as u8;
            pixel[2] = ((u16::from(pixel[2]) * 255 + a / 2) / a).min(255) as u8;
        }
    }
}

fn encode_with_compression<W: Write>(
    output: W,
    source: &ShmImage,
    selection: RectPx,
    marks: &[Mark],
    fonts: &mut Fonts,
    compression: png::Compression,
) -> Result<(), String> {
    let image = RectPx::new(0, 0, source.width(), source.height());
    let rect = marks::intersect(selection, image).ok_or("选区为空，无法导出")?;
    let mut encoder = png::Encoder::new(output, rect.width, rect.height);
    encoder.set_compression(compression);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut header = encoder
        .write_header()
        .map_err(|error| format!("写入 PNG 头部失败: {error}"))?;
    let mut writer = header
        .stream_writer()
        .map_err(|error| format!("创建 PNG 流失败: {error}"))?;
    let mut band_y = 0;
    while band_y < rect.height {
        let rows = BAND_ROWS.min(rect.height - band_y);
        let mut base = render_band(source, rect, band_y, rows, marks, fonts)?;
        // 有 alpha 通道的 PNG（例如透明贴图）写回文件时还原为直通 RGBA。
        if source.has_alpha() {
            unpremultiply_rgba(base.data_mut());
        }
        writer
            .write_all(base.data())
            .map_err(|error| format!("写入 PNG 像素失败: {error}"))?;
        band_y += rows;
    }
    writer
        .finish()
        .map_err(|error| format!("完成 PNG 写入失败: {error}"))?;
    header
        .finish()
        .map_err(|error| format!("完成 PNG 写入失败: {error}"))
}

fn write_ppm_bands<W: Write>(
    output: &mut W,
    source: &ShmImage,
    selection: RectPx,
    marks: &[Mark],
    fonts: &mut Fonts,
) -> Result<(), String> {
    let image = RectPx::new(0, 0, source.width(), source.height());
    let rect = marks::intersect(selection, image).ok_or("选区为空，无法导出")?;
    write!(output, "P6\n{} {}\n255\n", rect.width, rect.height)
        .map_err(|error| format!("写入 PPM 头部失败: {error}"))?;
    let mut rgb = vec![0u8; rect.width as usize * 3];
    let has_alpha = source.has_alpha();
    let row = rect.width as usize * 4;
    let mut band_y = 0;
    while band_y < rect.height {
        let rows = BAND_ROWS.min(rect.height - band_y);
        let base = render_band(source, rect, band_y, rows, marks, fonts)?;
        for line in base.data().chunks_exact(row) {
            for (src, dst) in line.chunks_exact(4).zip(rgb.chunks_exact_mut(3)) {
                if has_alpha {
                    // 预乘 RGBA 合成到白色背景，避免透明贴图导出 JPG 后变黑。
                    let inv_a = 255u8.saturating_sub(src[3]);
                    dst[0] = src[0].saturating_add(inv_a);
                    dst[1] = src[1].saturating_add(inv_a);
                    dst[2] = src[2].saturating_add(inv_a);
                } else {
                    dst[0] = src[0];
                    dst[1] = src[1];
                    dst[2] = src[2];
                }
            }
            output
                .write_all(&rgb)
                .map_err(|error| format!("写入 PPM 像素失败: {error}"))?;
        }
        band_y += rows;
    }
    output
        .flush()
        .map_err(|error| format!("刷新 PPM 像素失败: {error}"))
}

fn write_pam_bands<W: Write>(
    output: &mut W,
    source: &ShmImage,
    selection: RectPx,
    marks: &[Mark],
    fonts: &mut Fonts,
) -> Result<(), String> {
    let image = RectPx::new(0, 0, source.width(), source.height());
    let rect = marks::intersect(selection, image).ok_or("选区为空，无法导出")?;
    write!(
        output,
        "P7\nWIDTH {}\nHEIGHT {}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n",
        rect.width, rect.height
    )
    .map_err(|error| format!("写入 PAM 头部失败: {error}"))?;
    let mut band_y = 0;
    while band_y < rect.height {
        let rows = BAND_ROWS.min(rect.height - band_y);
        let mut base = render_band(source, rect, band_y, rows, marks, fonts)?;
        if source.has_alpha() {
            unpremultiply_rgba(base.data_mut());
        }
        output
            .write_all(base.data())
            .map_err(|error| format!("写入 PAM 像素失败: {error}"))?;
        band_y += rows;
    }
    output
        .flush()
        .map_err(|error| format!("刷新 PAM 像素失败: {error}"))
}

fn encode_jxl_with_cjxl(
    output: &Path,
    write_input: impl FnOnce(&mut BufWriter<ChildStdin>) -> Result<(), String>,
) -> Result<bool, String> {
    let mut child = match Command::new("cjxl")
        .arg("-")
        .arg(output)
        .args(["-d", "0", "-e", "3", "--quiet"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("启动 cjxl 失败: {e}")),
    };
    let write_res = if let Some(stdin) = child.stdin.take() {
        let mut writer = BufWriter::new(stdin);
        let res = write_input(&mut writer);
        let flush = writer.flush().map_err(|e| format!("刷新 cjxl 输入失败: {e}"));
        res.and(flush)
    } else {
        Err("无法打开 cjxl 标准输入".into())
    };
    let out = child
        .wait_with_output()
        .map_err(|e| format!("等待 cjxl 退出失败: {e}"))?;
    if !out.status.success() {
        return Err(command_error("cjxl", &out));
    }
    write_res?;
    Ok(true)
}

fn command_error(name: &str, output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = stderr.trim();
    if detail.is_empty() {
        format!("{name} 编码失败（退出码 {}）", output.status)
    } else {
        format!("{name} 编码失败: {detail}")
    }
}

fn run_encoder(program: &str, args: &[&std::ffi::OsStr]) -> Result<bool, String> {
    let output = match Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
    {
        Ok(output) => output,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("启动 {program} 失败: {e}")),
    };
    if !output.status.success() {
        return Err(command_error(program, &output));
    }
    Ok(true)
}

fn encode_jxl_from_file(input: &Path, output: &Path) -> Result<(), String> {
    let cjxl_args = [
        input.as_os_str(),
        output.as_os_str(),
        "-d".as_ref(),
        "0".as_ref(),
        "-e".as_ref(),
        "3".as_ref(),
        "--quiet".as_ref(),
    ];
    if run_encoder("cjxl", &cjxl_args)? {
        return Ok(());
    }
    let magick_args = [
        input.as_os_str(),
        "-quality".as_ref(),
        "100".as_ref(),
        output.as_os_str(),
    ];
    if run_encoder("magick", &magick_args)? {
        return Ok(());
    }
    Err("未找到 JXL 编码器，请安装 cjxl (libjxl) 或 ImageMagick".into())
}

fn encode_jpg_from_file_magick(input: &Path, output: &Path) -> Result<(), String> {
    let magick_args = [
        input.as_os_str(),
        "-background".as_ref(),
        "white".as_ref(),
        "-alpha".as_ref(),
        "remove".as_ref(),
        "-alpha".as_ref(),
        "off".as_ref(),
        "-quality".as_ref(),
        "92".as_ref(),
        output.as_os_str(),
    ];
    if run_encoder("magick", &magick_args)? {
        return Ok(());
    }
    Err("未找到 JPG 编码器，请安装 cjpeg (libjpeg-turbo) 或 ImageMagick".into())
}

fn encode_jpg_with_cjpeg(
    output: &Path,
    write_ppm: impl FnOnce(&mut BufWriter<ChildStdin>) -> Result<(), String>,
) -> Result<bool, String> {
    let mut child = match Command::new("cjpeg")
        .args(["-quality", "92", "-sample", "1x1", "-optimize", "-outfile"])
        .arg(output)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("启动 cjpeg 失败: {e}")),
    };
    let write_res = if let Some(stdin) = child.stdin.take() {
        let mut writer = BufWriter::new(stdin);
        let res = write_ppm(&mut writer);
        let flush = writer.flush().map_err(|e| format!("刷新 cjpeg 输入失败: {e}"));
        res.and(flush)
    } else {
        Err("无法打开 cjpeg 标准输入".into())
    };
    let out = child
        .wait_with_output()
        .map_err(|e| format!("等待 cjpeg 退出失败: {e}"))?;
    if !out.status.success() {
        return Err(command_error("cjpeg", &out));
    }
    write_res?;
    Ok(true)
}

fn encode_png_from_file_magick(input: &Path, output: &Path) -> Result<(), String> {
    let magick_args = [input.as_os_str(), output.as_os_str()];
    if run_encoder("magick", &magick_args)? {
        return Ok(());
    }
    Err("未找到 PNG 转换器，请安装 ImageMagick".into())
}

fn write_temp_png(
    dir: &Path,
    source: &ShmImage,
    selection: RectPx,
    marks: &[Mark],
    fonts: &mut Fonts,
) -> Result<tempfile::NamedTempFile, String> {
    let mut temp = tempfile::Builder::new()
        .suffix(".png")
        .tempfile_in(dir)
        .map_err(|e| format!("创建临时 PNG 失败: {e}"))?;
    {
        let mut writer = BufWriter::new(temp.as_file_mut());
        encode_with_compression(
            &mut writer,
            source,
            selection,
            marks,
            fonts,
            png::Compression::Fast,
        )?;
        writer.flush().map_err(|e| format!("无法写入临时 PNG: {e}"))?;
    }
    Ok(temp)
}

fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn write_source_to_path(
    output: &Path,
    source: &ShmImage,
    selection: RectPx,
    marks: &[Mark],
    fonts: &mut Fonts,
    compression: png::Compression,
    format: ImageFormat,
) -> Result<(), String> {
    match format {
        ImageFormat::Png => {
            let file = File::create(output).map_err(|e| format!("创建临时图片失败: {e}"))?;
            let mut writer = BufWriter::new(file);
            encode_with_compression(&mut writer, source, selection, marks, fonts, compression)?;
            writer.flush().map_err(|e| format!("无法写入图片: {e}"))
        }
        ImageFormat::Jxl => {
            if encode_jxl_with_cjxl(output, |stdin| {
                if source.has_alpha() {
                    write_pam_bands(stdin, source, selection, marks, fonts)
                } else {
                    write_ppm_bands(stdin, source, selection, marks, fonts)
                }
            })? {
                return Ok(());
            }
            let dir = parent_dir(output);
            let temp_png = write_temp_png(dir, source, selection, marks, fonts)?;
            encode_jxl_from_file(temp_png.path(), output)
        }
        ImageFormat::Jpg => {
            if encode_jpg_with_cjpeg(output, |stdin| {
                write_ppm_bands(stdin, source, selection, marks, fonts)
            })? {
                return Ok(());
            }
            let dir = parent_dir(output);
            let temp_png = write_temp_png(dir, source, selection, marks, fonts)?;
            encode_jpg_from_file_magick(temp_png.path(), output)
        }
    }
}

/// 先写入同目录临时文件，编码和刷新均成功后才替换目标。
pub fn save_png(
    path: &Path,
    source: &ShmImage,
    selection: RectPx,
    marks: &[Mark],
    fonts: &mut Fonts,
) -> Result<(), String> {
    save_with_compression(
        path,
        source,
        selection,
        marks,
        fonts,
        png::Compression::Balanced,
    )
}

pub fn save_with_compression(
    path: &Path,
    source: &ShmImage,
    selection: RectPx,
    marks: &[Mark],
    fonts: &mut Fonts,
    compression: png::Compression,
) -> Result<(), String> {
    save_file_format(
        path,
        source,
        selection,
        marks,
        fonts,
        compression,
        ImageFormat::Png,
    )
}

pub fn save_file_format(
    path: &Path,
    source: &ShmImage,
    selection: RectPx,
    marks: &[Mark],
    fonts: &mut Fonts,
    compression: png::Compression,
    format: ImageFormat,
) -> Result<(), String> {
    if format == ImageFormat::Png {
        return write_atomic(path, SaveMode::Replace, |out| {
            encode_with_compression(out, source, selection, marks, fonts, compression)
        })
        .map(|_| ());
    }
    write_atomic_path(path, SaveMode::Replace, |out| {
        write_source_to_path(out, source, selection, marks, fonts, compression, format)
    })
    .map(|_| ())
}

pub(crate) fn save_new(
    path: &Path,
    source: &ShmImage,
    selection: RectPx,
    marks: &[Mark],
    fonts: &mut Fonts,
    compression: png::Compression,
) -> Result<PathBuf, String> {
    save_new_format(
        path,
        source,
        selection,
        marks,
        fonts,
        compression,
        ImageFormat::Png,
    )
}

pub(crate) fn save_new_format(
    path: &Path,
    source: &ShmImage,
    selection: RectPx,
    marks: &[Mark],
    fonts: &mut Fonts,
    compression: png::Compression,
    format: ImageFormat,
) -> Result<PathBuf, String> {
    if format == ImageFormat::Png {
        return write_atomic(path, SaveMode::Unique, |out| {
            encode_with_compression(out, source, selection, marks, fonts, compression)
        });
    }
    write_atomic_path(path, SaveMode::Unique, |out| {
        write_source_to_path(out, source, selection, marks, fonts, compression, format)
    })
}

#[derive(Clone, Copy)]
pub(crate) enum SaveMode {
    Replace,
    Unique,
}

pub(crate) fn copy_image(source: &Path, target: &Path, mode: SaveMode) -> Result<PathBuf, String> {
    let mut file = File::open(source).map_err(|e| format!("读取贴图失败: {e}"))?;
    write_atomic(target, mode, |out| {
        std::io::copy(&mut file, out)
            .map(|_| ())
            .map_err(|e| format!("保存贴图失败: {e}"))
    })
}

/// 将已有图片按目标格式保存到 `target`；源与目标格式一致时直接复制。
pub(crate) fn convert_image_file(
    source: &Path,
    target: &Path,
    format: ImageFormat,
    mode: SaveMode,
) -> Result<PathBuf, String> {
    let source_format = ImageFormat::from_path(source);
    if source_format == Some(format) {
        return copy_image(source, target, mode);
    }
    write_atomic_path(target, mode, |out| match format {
        ImageFormat::Png => encode_png_from_file_magick(source, out),
        ImageFormat::Jxl => encode_jxl_from_file(source, out),
        ImageFormat::Jpg => {
            if let Ok(image) = ShmImage::read_png(source) {
                let rect = RectPx::new(0, 0, image.width(), image.height());
                let mut fonts = Fonts::new();
                if encode_jpg_with_cjpeg(out, |stdin| {
                    write_ppm_bands(stdin, &image, rect, &[], &mut fonts)
                })? {
                    return Ok(());
                }
            }
            encode_jpg_from_file_magick(source, out)
        }
    })
}

fn temp_for(path: &Path) -> Result<tempfile::NamedTempFile, String> {
    let dir = parent_dir(path);
    let mut builder = tempfile::Builder::new();
    let suffix;
    if let Some(ext) = path.extension().filter(|e| !e.is_empty()) {
        suffix = format!(".{}", ext.to_string_lossy());
        builder.suffix(&suffix);
    }
    builder
        .tempfile_in(dir)
        .map_err(|e| format!("创建临时图片失败: {e}"))
}

fn persist_temp(
    mut temp: tempfile::NamedTempFile,
    path: &Path,
    mode: SaveMode,
) -> Result<PathBuf, String> {
    // 自动命名可能在同一毫秒内冲突。原子尝试，避免先检查再创建的竞态。
    let mut target = path.to_owned();
    let mut suffix = 0u64;
    loop {
        let result = match mode {
            SaveMode::Replace => temp.persist(&target),
            SaveMode::Unique => temp.persist_noclobber(&target),
        };
        match result {
            Ok(_) => return Ok(target),
            Err(e)
                if matches!(mode, SaveMode::Unique)
                    && e.error.kind() == ErrorKind::AlreadyExists =>
            {
                temp = e.file;
                suffix += 1;
                let mut name = path.file_stem().ok_or("图片文件名为空")?.to_owned();
                name.push(format!("-{suffix}"));
                if let Some(ext) = path.extension().filter(|e| !e.is_empty()) {
                    name.push(".");
                    name.push(ext);
                }
                target.set_file_name(name);
            }
            Err(e) => return Err(format!("保存图片 {} 失败: {}", target.display(), e.error)),
        }
    }
}

fn write_atomic_path(
    path: &Path,
    mode: SaveMode,
    encode: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let temp = temp_for(path)?;
    encode(temp.path())?;
    persist_temp(temp, path, mode)
}

fn write_atomic(
    path: &Path,
    mode: SaveMode,
    encode: impl FnOnce(&mut BufWriter<&mut File>) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let mut temp = temp_for(path)?;
    {
        let mut writer = BufWriter::new(temp.as_file_mut());
        encode(&mut writer)?;
        writer.flush().map_err(|e| format!("无法写入图片: {e}"))?;
    }
    persist_temp(temp, path, mode)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pixels::{PixelSize, RgbaPixels};

    #[test]
    fn failed_export_preserves_existing_file_and_cleans_temp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.png");
        std::fs::write(&path, b"original").unwrap();
        let source = ShmImage::new(1, 1, 4).unwrap();
        assert!(
            save_png(
                &path,
                &source,
                RectPx::new(2, 2, 1, 1),
                &[],
                &mut Fonts::new()
            )
            .is_err()
        );
        let err = write_atomic(&path, SaveMode::Replace, |out| {
            out.write_all(b"partial").unwrap();
            Err("模拟中断".into())
        });
        assert!(err.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn generated_names_never_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("same.png");
        let source = ShmImage::new(1, 1, 4).unwrap();
        std::fs::write(&path, b"original").unwrap();
        for i in 1..=2 {
            let saved = save_new(
                &path,
                &source,
                RectPx::new(0, 0, 1, 1),
                &[],
                &mut Fonts::new(),
                png::Compression::Fast,
            )
            .unwrap();
            assert_eq!(saved, dir.path().join(format!("same-{i}.png")));
            ShmImage::read_png(&saved).unwrap();
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
    }

    #[test]
    fn fast_and_balanced_decode_to_the_same_pixels() {
        let mut source = ShmImage::new(128, 130, 512).unwrap();
        for (i, px) in source.bytes_mut().chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(&[i as u8, (i / 128) as u8, 90, 255]);
        }
        let dir = tempfile::tempdir().unwrap();
        let rect = RectPx::new(3, 1, 120, 129);
        for compression in [png::Compression::Balanced, png::Compression::Fast] {
            let path = dir.path().join("crop.png");
            save_with_compression(&path, &source, rect, &[], &mut Fonts::new(), compression)
                .unwrap();
            let decoded = ShmImage::read_png(&path).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (120, 129));
            for y in 0..129 {
                for x in 0..120 {
                    assert_eq!(decoded.rgba(x, y), source.rgba(x + 3, y + 1));
                }
            }
        }
    }

    #[test]
    fn streams_marked_selection_across_bands() {
        let size = PixelSize::new(40, 150).unwrap();
        let pixels = RgbaPixels::from_rgba(size, vec![200; 40 * 150 * 4]).unwrap();
        let source = ShmImage::from_rgba(&pixels).unwrap();
        let mut pen = Mark::new(marks::PEN, 20.0, 5.0, [255, 0, 0, 255], 4);
        pen.update(20.0, 145.0);
        let mut bytes = Vec::new();
        encode_png(
            &mut bytes,
            &source,
            RectPx::new(10, 0, 20, 150),
            &[pen],
            &mut Fonts::new(),
        )
        .unwrap();
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut out = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut out).unwrap();
        assert_eq!((info.width, info.height), (20, 150));
        // 跨过 64 行条带边界的笔迹连续存在。
        for y in [10usize, 63, 64, 128, 140] {
            let i = (y * 20 + 10) * 4;
            assert_eq!(&out[i..i + 4], &[255, 0, 0, 255], "row {y}");
        }
        assert_eq!(&out[0..4], &[200, 200, 200, 255]);
    }

    #[test]
    fn unique_collision_preserves_jxl_and_jpg_extension() {
        let dir = tempfile::tempdir().unwrap();
        for ext in ["jxl", "jpg"] {
            let path = dir.path().join(format!("shot.{ext}"));
            std::fs::write(&path, b"existing").unwrap();
            let saved = write_atomic_path(&path, SaveMode::Unique, |out| {
                std::fs::write(out, b"new").map_err(|e| e.to_string())
            })
            .unwrap();
            assert_eq!(saved, dir.path().join(format!("shot-1.{ext}")));
            assert_eq!(std::fs::read(&path).unwrap(), b"existing");
            assert_eq!(std::fs::read(&saved).unwrap(), b"new");
        }
    }

    #[test]
    fn exports_and_converts_jxl_and_jpg() {
        let has = |bin: &str| {
            Command::new("which")
                .arg(bin)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        let mut source = ShmImage::new(32, 24, 128).unwrap();
        for (i, px) in source.bytes_mut().chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(&[(i * 7) as u8, (i * 3) as u8, 180, 255]);
        }
        let dir = tempfile::tempdir().unwrap();
        let rect = RectPx::new(0, 0, 32, 24);
        let png_path = dir.path().join("src.png");
        save_png(&png_path, &source, rect, &[], &mut Fonts::new()).unwrap();

        if has("cjxl") || has("magick") {
            let jxl_path = save_new_format(
                &dir.path().join("out.jxl"),
                &source,
                rect,
                &[],
                &mut Fonts::new(),
                png::Compression::Balanced,
                ImageFormat::Jxl,
            )
            .unwrap();
            let bytes = std::fs::read(&jxl_path).unwrap();
            assert!(
                bytes.starts_with(&[0xFF, 0x0A])
                    || bytes.starts_with(&[0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ']),
                "unexpected JXL header: {:?}",
                &bytes[..bytes.len().min(12)]
            );
            let conv = convert_image_file(
                &png_path,
                &dir.path().join("conv.jxl"),
                ImageFormat::Jxl,
                SaveMode::Unique,
            )
            .unwrap();
            let cbytes = std::fs::read(&conv).unwrap();
            assert!(
                cbytes.starts_with(&[0xFF, 0x0A])
                    || cbytes.starts_with(&[0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' '])
            );

            // Also exercise transparent alpha export (PAM stdin path when cjxl is available).
            let mut alpha_source = ShmImage::new(32, 24, 128).unwrap();
            for (i, px) in alpha_source.bytes_mut().chunks_exact_mut(4).enumerate() {
                px.copy_from_slice(&[(i * 3) as u8, (i * 5) as u8, 128, 128]);
            }
            alpha_source.normalize(crate::shm_image::ChannelOrder::Bgra, false, false);
            let alpha_jxl = save_new_format(
                &dir.path().join("alpha.jxl"),
                &alpha_source,
                rect,
                &[],
                &mut Fonts::new(),
                png::Compression::Balanced,
                ImageFormat::Jxl,
            )
            .unwrap();
            let abytes = std::fs::read(&alpha_jxl).unwrap();
            assert!(
                abytes.starts_with(&[0xFF, 0x0A])
                    || abytes.starts_with(&[0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' '])
            );
        }

        if has("cjpeg") || has("magick") {
            let jpg_path = save_new_format(
                &dir.path().join("out.jpg"),
                &source,
                rect,
                &[],
                &mut Fonts::new(),
                png::Compression::Balanced,
                ImageFormat::Jpg,
            )
            .unwrap();
            let bytes = std::fs::read(&jpg_path).unwrap();
            assert!(bytes.starts_with(&[0xFF, 0xD8, 0xFF]));
            let conv = convert_image_file(
                &png_path,
                &dir.path().join("conv.jpg"),
                ImageFormat::Jpg,
                SaveMode::Unique,
            )
            .unwrap();
            assert!(std::fs::read(&conv).unwrap().starts_with(&[0xFF, 0xD8, 0xFF]));
        }

        let copied = convert_image_file(
            &png_path,
            &dir.path().join("same.png"),
            ImageFormat::Png,
            SaveMode::Unique,
        )
        .unwrap();
        assert_eq!(
            std::fs::read(&copied).unwrap(),
            std::fs::read(&png_path).unwrap()
        );
    }
}
