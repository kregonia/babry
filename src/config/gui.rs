//! GUI 外观、主题 ID、中英文字体、保存格式与 PNG 压缩等级配置。
use super::{default_config_path, path::nonempty_env_path, read_config_table};
use std::{env, fs, path::Path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "system" => Ok(Self::System),
            "light" => Ok(Self::Light),
            "dark" => Ok(Self::Dark),
            _ => Err("gui.appearance 必须为 system、light 或 dark".into()),
        }
    }

    pub fn is_dark(self) -> bool {
        match self {
            Self::Dark => true,
            Self::Light => false,
            Self::System => detect_system_dark(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontConfig {
    pub en: Option<String>,
    pub zh: Option<String>,
}

/// 每次加载字体时读取 `[font]` 配置；缺失配置文件或未声明 `[font]` 时使用系统默认。
pub fn resolve_font_config() -> Result<FontConfig, String> {
    read_font_config(default_config_path().as_deref())
}

fn read_font_config(path: Option<&Path>) -> Result<FontConfig, String> {
    let Some(table) = read_config_table(path)? else {
        return Ok(FontConfig::default());
    };
    parse_font_config(&table)
}

pub(crate) fn parse_font_config(table: &toml::Table) -> Result<FontConfig, String> {
    let Some(font_value) = table.get("font") else {
        return Ok(FontConfig::default());
    };
    let font_table = font_value.as_table().ok_or("[font] 必须是配置表")?;
    let parse_entry = |key: &str| -> Result<Option<String>, String> {
        let Some(value) = font_table.get(key) else {
            return Ok(None);
        };
        let raw = value
            .as_str()
            .ok_or_else(|| format!("font.{key} 必须是字符串"))?;
        if raw.contains('\n') || raw.contains('\r') {
            return Err(format!("font.{key} 不能包含换行符"));
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            Ok(None)
        } else {
            Ok(Some(trimmed.to_owned()))
        }
    };
    Ok(FontConfig {
        en: parse_entry("en")?,
        zh: parse_entry("zh")?,
    })
}

/// 每次截图或打开贴图菜单时读取外观设置；缺失配置文件或未声明 `[gui]` 时默认跟随系统。
pub fn resolve_appearance() -> Result<Appearance, String> {
    read_appearance_config(default_config_path().as_deref())
}

fn read_appearance_config(path: Option<&Path>) -> Result<Appearance, String> {
    let Some(table) = read_config_table(path)? else {
        return Ok(Appearance::default());
    };
    parse_appearance_config(&table)
}

pub(super) fn parse_appearance_config(table: &toml::Table) -> Result<Appearance, String> {
    let Some(gui_value) = table.get("gui") else {
        return Ok(Appearance::System);
    };
    let gui_table = gui_value.as_table().ok_or("[gui] 必须是配置表")?;
    let Some(appearance) = gui_table.get("appearance") else {
        return Ok(Appearance::System);
    };
    let key = appearance
        .as_str()
        .ok_or_else(|| "gui.appearance 必须为 system、light 或 dark".to_string())?;
    Appearance::parse(key)
}

pub fn validate_theme_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok("default".into());
    }
    if trimmed == "."
        || trimmed == ".."
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("gui.theme 只能使用字母、数字、点、短横线或下划线组成的主题标识符".into());
    }
    Ok(trimmed.to_owned())
}

/// 每次打开工作台、截图或贴图时读取 `[gui].theme`；未配置时回退 `"default"`。
pub fn resolve_theme_id() -> Result<String, String> {
    read_theme_id(default_config_path().as_deref())
}

fn read_theme_id(path: Option<&Path>) -> Result<String, String> {
    let Some(table) = read_config_table(path)? else {
        return Ok("default".into());
    };
    parse_theme_config(&table)
}

pub(super) fn parse_theme_config(table: &toml::Table) -> Result<String, String> {
    let Some(gui_value) = table.get("gui") else {
        return Ok("default".into());
    };
    let gui_table = gui_value.as_table().ok_or("[gui] 必须是配置表")?;
    let Some(theme_val) = gui_table.get("theme") else {
        return Ok("default".into());
    };
    let raw = theme_val
        .as_str()
        .ok_or_else(|| "gui.theme 必须是字符串".to_string())?;
    validate_theme_id(raw)
}

/// Wayland 工作台软件渲染单帧像素上限允许的手动范围。
pub const MIN_RENDER_PIXELS: u64 = 500_000;
pub const MAX_RENDER_PIXELS: u64 = 16_777_216;

/// Wayland 工作台软件渲染单帧像素上限。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderPixels {
    #[default]
    Auto,
    Manual(u64),
}

impl RenderPixels {
    pub fn manual_option(self) -> Option<u64> {
        match self {
            Self::Auto => None,
            Self::Manual(n) => Some(n),
        }
    }

    pub fn parse_str(value: &str) -> Result<Self, String> {
        if value.trim().eq_ignore_ascii_case("auto") {
            Ok(Self::Auto)
        } else {
            Err("gui.render_pixels 必须为 \"auto\" 或 500000..=16777216 之间的整数".into())
        }
    }

    pub fn from_u64(value: u64) -> Result<Self, String> {
        if (MIN_RENDER_PIXELS..=MAX_RENDER_PIXELS).contains(&value) {
            Ok(Self::Manual(value))
        } else {
            Err(format!(
                "gui.render_pixels 必须在 {MIN_RENDER_PIXELS}..={MAX_RENDER_PIXELS} 之间"
            ))
        }
    }
}

/// 读取 `[gui].render_pixels` 配置；缺失时默认为 `Auto`。
pub fn resolve_render_pixels() -> Result<RenderPixels, String> {
    read_render_pixels(default_config_path().as_deref())
}

fn read_render_pixels(path: Option<&Path>) -> Result<RenderPixels, String> {
    let Some(table) = read_config_table(path)? else {
        return Ok(RenderPixels::default());
    };
    parse_render_pixels(&table)
}

pub(super) fn parse_render_pixels(table: &toml::Table) -> Result<RenderPixels, String> {
    let Some(gui_value) = table.get("gui") else {
        return Ok(RenderPixels::Auto);
    };
    let gui_table = gui_value.as_table().ok_or("[gui] 必须是配置表")?;
    let Some(value) = gui_table.get("render_pixels") else {
        return Ok(RenderPixels::Auto);
    };
    if let Some(s) = value.as_str() {
        RenderPixels::parse_str(s)
    } else if let Some(n) = value.as_integer() {
        if n < 0 {
            Err(format!(
                "gui.render_pixels 必须在 {MIN_RENDER_PIXELS}..={MAX_RENDER_PIXELS} 之间"
            ))
        } else {
            RenderPixels::from_u64(n as u64)
        }
    } else {
        Err("gui.render_pixels 必须为 \"auto\" 或 500000..=16777216 之间的整数".into())
    }
}

/// 保存到磁盘的图片格式；复制、贴图内部临时文件和 OCR 仍固定使用 PNG。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageFormat {
    #[default]
    Png,
    Jxl,
    Jpg,
}

impl ImageFormat {
    pub fn key(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jxl => "jxl",
            Self::Jpg => "jpg",
        }
    }

    pub fn ext(self) -> &'static str {
        self.key()
    }

    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jxl => "image/jxl",
            Self::Jpg => "image/jpeg",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "png" => Ok(Self::Png),
            "jxl" => Ok(Self::Jxl),
            "jpg" | "jpeg" => Ok(Self::Jpg),
            _ => Err("save_format 必须为 png、jxl 或 jpg".into()),
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        Self::parse(ext).ok()
    }
}

/// 读取顶层 `save_format` 配置；缺失时默认为 `png`。
pub fn resolve_save_format() -> Result<ImageFormat, String> {
    read_save_format(default_config_path().as_deref())
}

fn read_save_format(path: Option<&Path>) -> Result<ImageFormat, String> {
    let Some(table) = read_config_table(path)? else {
        return Ok(ImageFormat::default());
    };
    parse_save_format(&table)
}

pub(super) fn parse_save_format(table: &toml::Table) -> Result<ImageFormat, String> {
    let Some(value) = table.get("save_format") else {
        return Ok(ImageFormat::default());
    };
    let raw = value
        .as_str()
        .ok_or_else(|| "save_format 必须为 png、jxl 或 jpg".to_string())?;
    ImageFormat::parse(raw)
}

pub(super) fn parse_compression(table: &toml::Table) -> Result<png::Compression, String> {
    match table.get("png_compression").map(toml::Value::as_str) {
        None | Some(Some("balanced")) => Ok(png::Compression::Balanced),
        Some(Some("fast")) => Ok(png::Compression::Fast),
        Some(Some("high")) => Ok(png::Compression::High),
        _ => Err("png_compression 必须为 fast、balanced 或 high".into()),
    }
}

fn detect_system_dark() -> bool {
    if let Ok(val) = env::var("BABRY_THEME") {
        let low = val.trim().to_ascii_lowercase();
        if low == "dark" {
            return true;
        }
        if low == "light" {
            return false;
        }
    }
    if let Ok(theme) = env::var("GTK_THEME") {
        let low = theme.trim().to_ascii_lowercase();
        if low.ends_with("-dark") || low.contains(":dark") {
            return true;
        }
        if low.contains(":light") {
            return false;
        }
    }
    let config_dir = nonempty_env_path("XDG_CONFIG_HOME")
        .filter(|path| path.is_absolute())
        .or_else(|| nonempty_env_path("HOME").map(|home| home.join(".config")));
    if let Some(dir) = config_dir {
        for sub in ["gtk-4.0/settings.ini", "gtk-3.0/settings.ini"] {
            if let Some(dark) = parse_gtk_settings_dark(&dir.join(sub)) {
                return dark;
            }
        }
        if let Some(dark) = parse_kdeglobals_dark(&dir.join("kdeglobals")) {
            return dark;
        }
    }
    true
}

fn parse_gtk_settings_dark(path: &Path) -> Option<bool> {
    let text = fs::read_to_string(path).ok()?;
    let mut theme_dark = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with(';')
            || line.starts_with('[')
        {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim().to_ascii_lowercase();
        if key == "gtk-application-prefer-dark-theme" {
            if matches!(val.as_str(), "1" | "true") {
                return Some(true);
            }
            if matches!(val.as_str(), "0" | "false") {
                return Some(false);
            }
        } else if key == "gtk-theme-name" && val.contains("dark") {
            theme_dark = Some(true);
        }
    }
    theme_dark
}

fn parse_kdeglobals_dark(path: &Path) -> Option<bool> {
    let text = fs::read_to_string(path).ok()?;
    let mut in_general = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            in_general = line.eq_ignore_ascii_case("[General]");
            continue;
        }
        if in_general
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == "ColorScheme"
        {
            let low = v.trim().to_ascii_lowercase();
            if low.contains("dark") {
                return Some(true);
            }
            if low.contains("light") {
                return Some(false);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::{EditorSettings, output_path_for};
    use super::*;

    #[test]
    fn save_format_defaults_to_png_and_validates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(read_save_format(Some(&path)).unwrap(), ImageFormat::Png);
        for (raw, expected) in [
            ("png", ImageFormat::Png),
            ("jxl", ImageFormat::Jxl),
            ("jpg", ImageFormat::Jpg),
            ("jpeg", ImageFormat::Jpg),
            ("JXL", ImageFormat::Jxl),
        ] {
            fs::write(&path, format!("save_format = '{raw}'\n")).unwrap();
            assert_eq!(read_save_format(Some(&path)).unwrap(), expected);
        }
        assert_eq!(
            output_path_for(dir.path(), ImageFormat::Jxl)
                .unwrap()
                .extension()
                .and_then(|e| e.to_str()),
            Some("jxl")
        );
        assert_eq!(
            output_path_for(dir.path(), ImageFormat::Jpg)
                .unwrap()
                .extension()
                .and_then(|e| e.to_str()),
            Some("jpg")
        );
        for invalid in ["save_format = 'webp'", "save_format = 123"] {
            fs::write(&path, invalid).unwrap();
            assert!(read_save_format(Some(&path)).is_err(), "accepted {invalid}");
        }
    }

    #[test]
    fn save_compression_is_optional_and_validated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert!(matches!(
            EditorSettings::read(Some(&path), None, true).map(|(s, _)| s.compression),
            Ok(png::Compression::Balanced)
        ));
        fs::write(&path, "png_compression = 'fast'").unwrap();
        assert!(matches!(
            EditorSettings::read(Some(&path), None, true).map(|(s, _)| s.compression),
            Ok(png::Compression::Fast)
        ));
        fs::write(&path, "png_compression = 7").unwrap();
        assert!(
            EditorSettings::read(Some(&path), None, true)
                .map(|(s, _)| s.compression)
                .is_err()
        );
    }

    #[test]
    fn appearance_config_parses_modes_and_rejects_invalid_values() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("config.toml");

        assert_eq!(
            read_appearance_config(Some(&config_path)).unwrap(),
            Appearance::System
        );

        fs::write(&config_path, "save_dir = '~/Shots'\n").unwrap();
        assert_eq!(
            read_appearance_config(Some(&config_path)).unwrap(),
            Appearance::System
        );

        for (raw, expected) in [
            ("system", Appearance::System),
            ("light", Appearance::Light),
            ("dark", Appearance::Dark),
        ] {
            fs::write(&config_path, format!("[gui]\nappearance = '{raw}'\n")).unwrap();
            assert_eq!(
                read_appearance_config(Some(&config_path)).unwrap(),
                expected
            );
        }

        assert!(Appearance::Dark.is_dark());
        assert!(!Appearance::Light.is_dark());

        for invalid in [
            "gui = 1",
            "[gui]\nappearance = 7",
            "[gui]\nappearance = 'blue'",
        ] {
            fs::write(&config_path, invalid).unwrap();
            assert!(
                read_appearance_config(Some(&config_path)).is_err(),
                "accepted invalid appearance config: {invalid}"
            );
        }
    }

    #[test]
    fn font_config_parses_en_zh_and_rejects_invalid_values() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("config.toml");

        assert_eq!(
            read_font_config(Some(&config_path)).unwrap(),
            FontConfig::default()
        );

        fs::write(&config_path, "[font]\nen = '  '\nzh = ''\n").unwrap();
        assert_eq!(
            read_font_config(Some(&config_path)).unwrap(),
            FontConfig::default()
        );

        fs::write(
            &config_path,
            "[font]\nen = ' DejaVu Sans '\nzh = 'Noto Sans CJK SC'\n",
        )
        .unwrap();
        assert_eq!(
            read_font_config(Some(&config_path)).unwrap(),
            FontConfig {
                en: Some("DejaVu Sans".into()),
                zh: Some("Noto Sans CJK SC".into()),
            }
        );

        for invalid in [
            "font = 1",
            "[font]\nen = 7",
            "[font]\nzh = true",
            "[font]\nen = \"DejaVu\\nSans\"",
            "[font]\nzh = \"Noto\\rSC\"",
        ] {
            fs::write(&config_path, invalid).unwrap();
            assert!(
                read_font_config(Some(&config_path)).is_err(),
                "accepted invalid font config: {invalid}"
            );
        }
    }

    #[test]
    fn theme_config_validates_id_and_defaults_to_default() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("config.toml");

        assert_eq!(read_theme_id(Some(&config_path)).unwrap(), "default");
        fs::write(&config_path, "[gui]\ntheme = ''\n").unwrap();
        assert_eq!(read_theme_id(Some(&config_path)).unwrap(), "default");

        fs::write(&config_path, "[gui]\ntheme = 'snipaste-flat'\n").unwrap();
        assert_eq!(read_theme_id(Some(&config_path)).unwrap(), "snipaste-flat");

        for invalid in [
            "[gui]\ntheme = 123",
            "[gui]\ntheme = '../evil'",
            "[gui]\ntheme = 'a/b'",
            "[gui]\ntheme = 'a\\b'",
            "[gui]\ntheme = 'has space'",
        ] {
            fs::write(&config_path, invalid).unwrap();
            assert!(
                read_theme_id(Some(&config_path)).is_err(),
                "accepted invalid theme config: {invalid}"
            );
        }
    }

    #[test]
    fn render_pixels_parses_auto_and_validates_bounds() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("config.toml");

        assert_eq!(
            read_render_pixels(Some(&config_path)).unwrap(),
            RenderPixels::Auto
        );
        fs::write(&config_path, "[gui]\nrender_pixels = 'auto'\n").unwrap();
        assert_eq!(
            read_render_pixels(Some(&config_path)).unwrap(),
            RenderPixels::Auto
        );
        fs::write(&config_path, "[gui]\nrender_pixels = 'AUTO'\n").unwrap();
        assert_eq!(
            read_render_pixels(Some(&config_path)).unwrap(),
            RenderPixels::Auto
        );

        fs::write(&config_path, "[gui]\nrender_pixels = 500000\n").unwrap();
        assert_eq!(
            read_render_pixels(Some(&config_path)).unwrap(),
            RenderPixels::Manual(500_000)
        );
        fs::write(&config_path, "[gui]\nrender_pixels = 16777216\n").unwrap();
        assert_eq!(
            read_render_pixels(Some(&config_path)).unwrap(),
            RenderPixels::Manual(16_777_216)
        );

        for invalid in [
            "[gui]\nrender_pixels = 499999\n",
            "[gui]\nrender_pixels = 16777217\n",
            "[gui]\nrender_pixels = -1\n",
            "[gui]\nrender_pixels = 'high'\n",
            "[gui]\nrender_pixels = true\n",
        ] {
            fs::write(&config_path, invalid).unwrap();
            assert!(
                read_render_pixels(Some(&config_path)).is_err(),
                "accepted invalid render_pixels: {invalid}"
            );
        }
    }
}
