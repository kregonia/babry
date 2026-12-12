//! 选区导出：按条带合成截图与标注并流式编码 PNG。
//!
//! 峰值内存只与选区宽度乘以条带高度有关，不再为导出复制整张选区图像。
use crate::{
    core::RectPx,
    font::Fonts,
    marks::{self, Mark},
    shm_image::ShmImage,
};
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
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
    let row = rect.width as usize * 4;
    let mut band_y = 0;
    while band_y < rect.height {
        let rows = BAND_ROWS.min(rect.height - band_y);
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
        // 有 alpha 通道的 PNG（例如透明贴图）写回文件时还原为直通 RGBA。
        if source.has_alpha() {
            for pixel in base.data_mut().chunks_exact_mut(4) {
                let a = u16::from(pixel[3]);
                if a > 0 && a < 255 {
                    pixel[0] = ((u16::from(pixel[0]) * 255 + a / 2) / a).min(255) as u8;
                    pixel[1] = ((u16::from(pixel[1]) * 255 + a / 2) / a).min(255) as u8;
                    pixel[2] = ((u16::from(pixel[2]) * 255 + a / 2) / a).min(255) as u8;
                }
            }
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
    write_atomic(path, SaveMode::Replace, |out| {
        encode_with_compression(out, source, selection, marks, fonts, compression)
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
    write_atomic(path, SaveMode::Unique, |out| {
        encode_with_compression(out, source, selection, marks, fonts, compression)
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

fn write_atomic(
    path: &Path,
    mode: SaveMode,
    encode: impl FnOnce(&mut BufWriter<&mut File>) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp =
        tempfile::NamedTempFile::new_in(dir).map_err(|e| format!("创建临时图片失败: {e}"))?;
    {
        let mut writer = BufWriter::new(temp.as_file_mut());
        encode(&mut writer)?;
        writer.flush().map_err(|e| format!("无法写入图片: {e}"))?;
    }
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
                    && e.error.kind() == std::io::ErrorKind::AlreadyExists =>
            {
                temp = e.file;
                suffix += 1;
                let mut name = path.file_stem().ok_or("图片文件名为空")?.to_owned();
                name.push(format!("-{suffix}.png"));
                target.set_file_name(name);
            }
            Err(e) => return Err(format!("保存图片 {} 失败: {}", target.display(), e.error)),
        }
    }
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
}
