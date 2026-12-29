//! Babry 配置加载与校验入口。
//!
//! 按职责拆分为：
//! - `gui`：外观、主题 ID、中英文字体、保存格式与 PNG 压缩等级
//! - `ocr`：OCR 后端、镜像源、超时与自启动
//! - `tools`：各标注工具像素范围与 niri 窗口边框
//! - `path`：XDG 路径解析、主目录展开与输出文件名生成
mod gui;
mod ocr;
mod path;
mod tools;
mod translate;

pub use gui::{
    Appearance, FontConfig, ImageFormat, MAX_RENDER_PIXELS, MIN_RENDER_PIXELS, RenderPixels,
    resolve_appearance, resolve_font_config, resolve_render_pixels, resolve_save_format,
    resolve_theme_id, validate_theme_id,
};
pub(crate) use gui::parse_font_config;
pub use ocr::{
    OcrAfterCopy, OcrCommand, OcrConfig, OcrFormat, OcrInput, OcrMirrors, resolve_ocr_config,
};
pub use translate::{
    DEFAULT_LANGUAGES, TranslateConfig, TranslateFormat, TranslateInput, language_label,
    language_short, persist_translate_target_lang, resolve_translate_config,
};
pub use path::{default_config_path, output_path, output_path_for, resolve_save_dir};
pub use tools::{
    NiriBorderWidth, NiriConfig, ToolSizeConfig, ToolsConfig, resolve_niri_config,
    resolve_tools_config,
};

use gui::{
    parse_appearance_config, parse_compression, parse_render_pixels, parse_save_format,
    parse_theme_config,
};
use ocr::parse_ocr_config;
use path::{SavePaths, nonempty_env_path};
use std::{fs, path::Path};
use tools::{parse_niri_config, parse_tools_config};
use translate::parse_translate_config;

fn read_config_table(path: Option<&Path>) -> Result<Option<toml::Table>, String> {
    let Some(path) = path else {
        return Ok(None);
    };
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("无法读取配置文件 {}：{error}", path.display())),
    };
    let table: toml::Table = content
        .parse()
        .map_err(|error| format!("无法解析配置文件 {}：{error}", path.display()))?;
    Ok(Some(table))
}

/// 每次编辑会话共享同一个配置快照。下次启动时重新读取，不跨请求缓存。
pub struct EditorSettings {
    pub tools: ToolsConfig,
    pub ocr: OcrConfig,
    pub translate: TranslateConfig,
    pub appearance: Appearance,
    pub theme: String,
    pub render_pixels: RenderPixels,
    pub font: FontConfig,
    pub save_format: ImageFormat,
    pub compression: png::Compression,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            tools: ToolsConfig::default(),
            ocr: OcrConfig::default(),
            translate: TranslateConfig::default(),
            appearance: Appearance::default(),
            theme: "default".into(),
            render_pixels: RenderPixels::default(),
            font: FontConfig::default(),
            save_format: ImageFormat::default(),
            compression: png::Compression::default(),
        }
    }
}

impl EditorSettings {
    pub fn load(capture: bool) -> Result<(Self, NiriConfig), String> {
        let path = default_config_path();
        let home = nonempty_env_path("HOME");
        Self::read(path.as_deref(), home.as_deref(), capture)
    }

    pub(crate) fn read(
        path: Option<&Path>,
        home: Option<&Path>,
        capture: bool,
    ) -> Result<(Self, NiriConfig), String> {
        let Some(path) = path else {
            return Ok(Default::default());
        };
        let Some(table) = read_config_table(Some(path))? else {
            return Ok(Default::default());
        };
        let settings = Self {
            tools: parse_tools_config(path, &table)?,
            ocr: parse_ocr_config(path, &table, home)?,
            translate: parse_translate_config(path, &table, home)?,
            appearance: parse_appearance_config(&table)?,
            theme: parse_theme_config(&table)?,
            render_pixels: parse_render_pixels(&table)?,
            font: parse_font_config(&table)?,
            save_format: parse_save_format(&table)?,
            compression: parse_compression(&table)?,
        };
        let niri = if capture {
            parse_niri_config(path, &table)?
        } else {
            NiriConfig::default()
        };
        Ok((settings, niri))
    }
}

/// 由设置界面在同目录的临时文件上校验，成功后才原子替换真实配置。
/// 不应用 CLI 或环境变量中的覆盖，以免遮住配置文件里的错误。
pub fn validate_file_with_translate(
    path: &Path,
) -> Result<(NiriConfig, ToolsConfig, OcrConfig, TranslateConfig), String> {
    let mut paths = SavePaths::from_env()?;
    paths.config = Some(path.to_path_buf());
    paths.env_save_dir = None;
    paths.resolve(None)?;
    let (settings, niri) = EditorSettings::read(Some(path), paths.home.as_deref(), true)?;
    Ok((niri, settings.tools, settings.ocr, settings.translate))
}

/// 兼容旧调用点：校验配置并返回 `(niri, tools, ocr)`。
pub fn validate_file(path: &Path) -> Result<(NiriConfig, ToolsConfig, OcrConfig), String> {
    let (niri, tools, ocr, _) = validate_file_with_translate(path)?;
    Ok((niri, tools, ocr))
}
