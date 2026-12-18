use std::{
    env, fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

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

fn parse_appearance_config(table: &toml::Table) -> Result<Appearance, String> {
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

fn parse_theme_config(table: &toml::Table) -> Result<String, String> {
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

/// 每次截图请求读取配置，后台运行期间修改默认目录也能在下次唤起生效。
pub fn resolve_save_dir(cli_dir: Option<&Path>) -> Result<PathBuf, String> {
    SavePaths::from_env()?.resolve(cli_dir)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NiriBorderWidth {
    Auto,
    LogicalPx(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NiriConfig {
    pub border_width: NiriBorderWidth,
    pub include_border: bool,
}

impl Default for NiriConfig {
    fn default() -> Self {
        Self {
            border_width: NiriBorderWidth::Auto,
            include_border: true,
        }
    }
}

/// 每次截图请求读取 niri 边框配置；缺失配置文件或未声明 `[niri]` 时回退默认值。
pub fn resolve_niri_config() -> Result<NiriConfig, String> {
    read_niri_config(default_config_path().as_deref())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OcrCommand {
    Args(Vec<String>),
    Shell(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OcrInput {
    #[default]
    File,
    Stdin,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OcrFormat {
    #[default]
    Auto,
    Json,
    Text,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OcrAfterCopy {
    #[default]
    Keep,
    Close,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OcrMirrors {
    pub pip: Option<String>,
    pub pytorch: Option<String>,
    pub hf: Option<String>,
}

impl OcrMirrors {
    pub fn parse_mirror_url(field: &str, raw: &str) -> Result<Option<String>, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        if !trimmed.starts_with("https://")
            || trimmed.len() <= "https://".len()
            || trimmed
                .chars()
                .any(|c| c.is_ascii_whitespace() || c.is_control())
        {
            return Err(format!("{field} 必须是有效的 https:// 镜像地址"));
        }
        Ok(Some(trimmed.to_owned()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OcrConfig {
    /// 仅决定是否随 Babry 启动，当前进程状态由 OCR 后台管理器检测。
    pub autostart: bool,
    pub controls: Option<crate::ocr_worker::Controls>,
    pub enabled: Option<bool>,
    pub command: Option<OcrCommand>,
    pub socket: Option<PathBuf>,
    pub input: OcrInput,
    pub format: OcrFormat,
    pub timeout_ms: u64,
    pub after_copy: OcrAfterCopy,
    pub mirrors: OcrMirrors,
}

impl Default for OcrConfig {
    fn default() -> Self {
        Self {
            autostart: true,
            controls: None,
            enabled: None,
            command: None,
            socket: None,
            input: OcrInput::File,
            format: OcrFormat::Auto,
            timeout_ms: 3_000,
            after_copy: OcrAfterCopy::Keep,
            mirrors: OcrMirrors::default(),
        }
    }
}

impl OcrConfig {
    /// 默认隐藏 OCR 按钮；仅当配置了外部命令或 socket 且未显式关闭时才显示并启用。
    pub fn is_available(&self) -> bool {
        self.enabled.unwrap_or(true) && (self.command.is_some() || self.socket.is_some())
    }
}

/// 每次截图请求读取 OCR 配置；未配置 `[ocr]` 时返回默认（隐藏按钮）。
pub fn resolve_ocr_config() -> Result<OcrConfig, String> {
    let home = nonempty_env_path("HOME");
    read_ocr_config(default_config_path().as_deref(), home.as_deref())
}

const MAX_TOOL_PIXEL: u32 = 1024;
const MAX_BLUR_STRENGTH: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolSizeConfig {
    pub min: u32,
    pub max: u32,
    pub default: u32,
}

impl ToolSizeConfig {
    pub const fn new(min: u32, max: u32, default: u32) -> Self {
        Self { min, max, default }
    }

    pub fn clamp(self, value: u32) -> u32 {
        value.clamp(self.min, self.max)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolsConfig {
    pub rectangle: ToolSizeConfig,
    pub square: ToolSizeConfig,
    pub circle: ToolSizeConfig,
    pub line: ToolSizeConfig,
    pub arrow: ToolSizeConfig,
    pub pen: ToolSizeConfig,
    pub text: ToolSizeConfig,
    pub number: ToolSizeConfig,
    pub mosaic: ToolSizeConfig,
    pub blur: ToolSizeConfig,
    pub blur_strength: ToolSizeConfig,
    pub eraser: ToolSizeConfig,
    pub highlighter: ToolSizeConfig,
}

impl Default for ToolsConfig {
    fn default() -> Self {
        let stroke = ToolSizeConfig::new(1, 64, 4);
        let text = ToolSizeConfig::new(12, 72, 24);
        Self {
            rectangle: stroke,
            square: stroke,
            circle: stroke,
            line: stroke,
            arrow: stroke,
            pen: stroke,
            text,
            number: text,
            mosaic: stroke,
            blur: stroke,
            blur_strength: ToolSizeConfig::new(1, 20, 8),
            eraser: stroke,
            highlighter: stroke,
        }
    }
}

/// 每次截图请求读取各工具像素范围与默认值；未配置 `[tools]` 时使用内置默认范围。
pub fn resolve_tools_config() -> Result<ToolsConfig, String> {
    read_tools_config(default_config_path().as_deref())
}

fn read_ocr_config(path: Option<&Path>, home: Option<&Path>) -> Result<OcrConfig, String> {
    let Some(table) = read_config_table(path)? else {
        return Ok(OcrConfig::default());
    };
    parse_ocr_config(path.unwrap(), &table, home)
}

fn parse_ocr_config(
    path: &Path,
    table: &toml::Table,
    home: Option<&Path>,
) -> Result<OcrConfig, String> {
    let Some(ocr_value) = table.get("ocr") else {
        return Ok(OcrConfig::default());
    };
    let ocr_table = ocr_value
        .as_table()
        .ok_or_else(|| format!("配置 {} 的 [ocr] 必须是配置表", path.display()))?;
    let base = path.parent().expect("config file has a directory");
    let mut config = OcrConfig::default();

    // 0.6.2 通过 background 记录用户上一次的手动启停选择。
    for key in ["autostart", "background"] {
        if let Some(value) = ocr_table.get(key) {
            config.autostart = value
                .as_bool()
                .ok_or_else(|| format!("ocr.{key} 必须是布尔值"))?;
            break;
        }
    }
    let field = |name| -> Result<Option<&str>, String> {
        ocr_table
            .get(name)
            .map(|val| {
                val.as_str()
                    .ok_or_else(|| format!("ocr.{name} 必须是字符串"))
            })
            .transpose()
    };
    config.controls = crate::ocr_worker::Controls::parse(
        field("start_command")?,
        field("kill_command")?,
        field("status_command")?,
    )?;
    if let Some(enabled) = ocr_table.get("enabled") {
        config.enabled = Some(enabled.as_bool().ok_or_else(|| {
            format!(
                "配置 {} 的 ocr.enabled 必须是布尔值 (true/false)",
                path.display()
            )
        })?);
    }
    if let Some(command_value) = ocr_table.get("command") {
        config.command = Some(match command_value {
            toml::Value::String(cmd) if !cmd.trim().is_empty() => OcrCommand::Shell(cmd.clone()),
            toml::Value::Array(items) if !items.is_empty() => {
                let mut args = Vec::with_capacity(items.len());
                for (index, item) in items.iter().enumerate() {
                    let arg = item
                        .as_str()
                        .filter(|value| !value.is_empty())
                        .ok_or_else(|| {
                            format!(
                                "配置 {} 的 ocr.command 数组元素必须是非空字符串",
                                path.display()
                            )
                        })?;
                    if index == 0
                        && (arg.starts_with("~/")
                            || arg.starts_with("$HOME/")
                            || arg.starts_with("${HOME}/")
                            || arg.contains('/'))
                    {
                        let expanded = expand_path(Path::new(arg), home, base)?;
                        args.push(expanded.to_string_lossy().into_owned());
                    } else {
                        args.push(arg.to_string());
                    }
                }
                OcrCommand::Args(args)
            }
            _ => {
                return Err(format!(
                    "配置 {} 的 ocr.command 必须是非空字符串或非空字符串数组",
                    path.display()
                ));
            }
        });
    }
    if let Some(socket_value) = ocr_table.get("socket") {
        let raw = socket_value
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("配置 {} 的 ocr.socket 必须是非空字符串", path.display()))?;
        config.socket = Some(expand_path(Path::new(raw), home, base)?);
    }
    if config.command.is_some() && config.socket.is_some() {
        return Err(format!(
            "配置 {} 的 [ocr] 不能同时设置 command 和 socket",
            path.display()
        ));
    }
    if config.enabled == Some(true) && config.command.is_none() && config.socket.is_none() {
        return Err(format!(
            "配置 {} 启用了 [ocr]，但未设置 command 或 socket",
            path.display()
        ));
    }
    if let Some(input_value) = ocr_table.get("input") {
        config.input = match input_value.as_str() {
            Some("file") => OcrInput::File,
            Some("stdin") => OcrInput::Stdin,
            _ => {
                return Err(format!(
                    "配置 {} 的 ocr.input 必须是 \"file\" 或 \"stdin\"",
                    path.display()
                ));
            }
        };
    }
    if let Some(format_value) = ocr_table.get("format") {
        config.format = match format_value.as_str() {
            Some("auto") => OcrFormat::Auto,
            Some("json") => OcrFormat::Json,
            Some("text") => OcrFormat::Text,
            _ => {
                return Err(format!(
                    "配置 {} 的 ocr.format 必须是 \"auto\"、\"json\" 或 \"text\"",
                    path.display()
                ));
            }
        };
    }
    if let Some(timeout_value) = ocr_table.get("timeout_ms") {
        let ms = timeout_value
            .as_integer()
            .filter(|value| *value > 0)
            .ok_or_else(|| format!("配置 {} 的 ocr.timeout_ms 必须是正整数", path.display()))?;
        config.timeout_ms = ms as u64;
    }
    if let Some(after_value) = ocr_table.get("after_copy") {
        config.after_copy = match after_value.as_str() {
            Some("keep") => OcrAfterCopy::Keep,
            Some("close") => OcrAfterCopy::Close,
            _ => {
                return Err(format!(
                    "配置 {} 的 ocr.after_copy 必须是 \"keep\" 或 \"close\"",
                    path.display()
                ));
            }
        };
    }
    config.mirrors = OcrMirrors {
        pip: field("pip_mirror")?
            .map(|raw| OcrMirrors::parse_mirror_url("ocr.pip_mirror", raw))
            .transpose()?
            .flatten(),
        pytorch: field("pytorch_mirror")?
            .map(|raw| OcrMirrors::parse_mirror_url("ocr.pytorch_mirror", raw))
            .transpose()?
            .flatten(),
        hf: field("hf_mirror")?
            .map(|raw| OcrMirrors::parse_mirror_url("ocr.hf_mirror", raw))
            .transpose()?
            .flatten(),
    };
    Ok(config)
}

/// CLI 与设置页共享同一套 XDG 路径规则。
pub fn default_config_path() -> Option<PathBuf> {
    let home = nonempty_env_path("HOME");
    nonempty_env_path("XDG_CONFIG_HOME")
        .filter(|path| path.is_absolute())
        .or_else(|| home.map(|home| home.join(".config")))
        .map(|base| base.join("babry/config.toml"))
}

fn read_config_table(path: Option<&Path>) -> Result<Option<toml::Table>, String> {
    let Some(path) = path else {
        return Ok(None);
    };
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读取配置失败 {}: {error}", path.display())),
    };
    let table: toml::Table = content
        .parse()
        .map_err(|error| format!("解析配置失败 {}: {error}", path.display()))?;
    Ok(Some(table))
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

fn parse_save_format(table: &toml::Table) -> Result<ImageFormat, String> {
    let Some(value) = table.get("save_format") else {
        return Ok(ImageFormat::default());
    };
    let raw = value
        .as_str()
        .ok_or_else(|| "save_format 必须为 png、jxl 或 jpg".to_string())?;
    ImageFormat::parse(raw)
}

/// 每次编辑会话共享同一个配置快照。下次启动时重新读取，不跨请求缓存。
pub struct EditorSettings {
    pub tools: ToolsConfig,
    pub ocr: OcrConfig,
    pub appearance: Appearance,
    pub theme: String,
    pub font: FontConfig,
    pub save_format: ImageFormat,
    pub compression: png::Compression,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            tools: ToolsConfig::default(),
            ocr: OcrConfig::default(),
            appearance: Appearance::default(),
            theme: "default".into(),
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

    fn read(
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
            appearance: parse_appearance_config(&table)?,
            theme: parse_theme_config(&table)?,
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

fn parse_compression(table: &toml::Table) -> Result<png::Compression, String> {
    match table.get("png_compression").map(toml::Value::as_str) {
        None | Some(Some("balanced")) => Ok(png::Compression::Balanced),
        Some(Some("fast")) => Ok(png::Compression::Fast),
        Some(Some("high")) => Ok(png::Compression::High),
        _ => Err("png_compression 必须为 fast、balanced 或 high".into()),
    }
}

/// 由设置界面在同目录的临时文件上校验，成功后才原子替换真实配置。
/// 不应用 CLI 或环境变量中的覆盖，以免遮住配置文件里的错误。
pub fn validate_file(path: &Path) -> Result<(NiriConfig, ToolsConfig, OcrConfig), String> {
    let mut paths = SavePaths::from_env()?;
    paths.config = Some(path.to_path_buf());
    paths.env_save_dir = None;
    paths.resolve(None)?;
    let (settings, niri) = EditorSettings::read(Some(path), paths.home.as_deref(), true)?;
    Ok((niri, settings.tools, settings.ocr))
}

fn read_niri_config(path: Option<&Path>) -> Result<NiriConfig, String> {
    let Some(table) = read_config_table(path)? else {
        return Ok(NiriConfig::default());
    };
    parse_niri_config(path.unwrap(), &table)
}

fn parse_niri_config(path: &Path, table: &toml::Table) -> Result<NiriConfig, String> {
    let Some(niri_value) = table.get("niri") else {
        return Ok(NiriConfig::default());
    };
    let niri_table = niri_value
        .as_table()
        .ok_or_else(|| format!("配置 {} 的 [niri] 必须是配置表", path.display()))?;
    let mut config = NiriConfig::default();
    if let Some(width_value) = niri_table.get("border_width") {
        config.border_width = match width_value {
            toml::Value::String(text) if text == "auto" => NiriBorderWidth::Auto,
            toml::Value::Integer(value) if *value >= 0 => NiriBorderWidth::LogicalPx(*value as f64),
            toml::Value::Float(value) if value.is_finite() && *value >= 0.0 => {
                NiriBorderWidth::LogicalPx(*value)
            }
            _ => {
                return Err(format!(
                    "配置 {} 的 niri.border_width 必须是 \"auto\" 或非负数字",
                    path.display()
                ));
            }
        };
    }
    if let Some(include_value) = niri_table.get("include_border") {
        config.include_border = include_value.as_bool().ok_or_else(|| {
            format!(
                "配置 {} 的 niri.include_border 必须是布尔值 (true/false)",
                path.display()
            )
        })?;
    }
    Ok(config)
}

fn read_bounded_u32(
    value: &toml::Value,
    ceiling: u32,
    path: &Path,
    field: &str,
) -> Result<u32, String> {
    let Some(number) = value.as_integer() else {
        return Err(format!(
            "配置 {} 的 {field} 必须是 1..={ceiling} 的整数",
            path.display()
        ));
    };
    if !(1..=i64::from(ceiling)).contains(&number) {
        return Err(format!(
            "配置 {} 的 {field} 必须是 1..={ceiling} 的整数",
            path.display()
        ));
    }
    Ok(number as u32)
}

fn parse_tool_range(
    table: &toml::Table,
    path: &Path,
    section: &str,
    base: ToolSizeConfig,
    keys: (&str, &str, &str),
    ceiling: u32,
    allowed_keys: &[&str],
) -> Result<ToolSizeConfig, String> {
    for key in table.keys() {
        if !allowed_keys.contains(&key.as_str()) {
            return Err(format!(
                "配置 {} 的 tools.{section}.{key} 不是有效的工具参数（支持 {}）",
                path.display(),
                allowed_keys.join(", ")
            ));
        }
    }
    let (min_key, max_key, default_key) = keys;
    let min = match table.get(min_key) {
        Some(value) => {
            read_bounded_u32(value, ceiling, path, &format!("tools.{section}.{min_key}"))?
        }
        None => base.min,
    };
    let max = match table.get(max_key) {
        Some(value) => {
            read_bounded_u32(value, ceiling, path, &format!("tools.{section}.{max_key}"))?
        }
        None => base.max,
    };
    if min > max {
        return Err(format!(
            "配置 {} 的 tools.{section}.{min_key} ({min}) 不能大于 {max_key} ({max})",
            path.display()
        ));
    }
    let default = match table.get(default_key) {
        Some(value) => {
            let explicit = read_bounded_u32(
                value,
                ceiling,
                path,
                &format!("tools.{section}.{default_key}"),
            )?;
            if !(min..=max).contains(&explicit) {
                return Err(format!(
                    "配置 {} 的 tools.{section}.{default_key} ({explicit}) 必须在 [{min}, {max}] 范围内",
                    path.display()
                ));
            }
            explicit
        }
        None => base.default.clamp(min, max),
    };
    Ok(ToolSizeConfig::new(min, max, default))
}

fn tool_subtable<'a>(
    tools_table: &'a toml::Table,
    path: &Path,
    name: &str,
) -> Result<Option<&'a toml::Table>, String> {
    let Some(value) = tools_table.get(name) else {
        return Ok(None);
    };
    let table = value
        .as_table()
        .ok_or_else(|| format!("配置 {} 的 [tools.{name}] 必须是配置表", path.display()))?;
    Ok(Some(table))
}

fn read_tools_config(path: Option<&Path>) -> Result<ToolsConfig, String> {
    let Some(table) = read_config_table(path)? else {
        return Ok(ToolsConfig::default());
    };
    parse_tools_config(path.unwrap(), &table)
}

fn parse_tools_config(path: &Path, table: &toml::Table) -> Result<ToolsConfig, String> {
    const VALID_TOOLS: [&str; 14] = [
        "shape",
        "rectangle",
        "square",
        "circle",
        "line",
        "arrow",
        "pen",
        "text",
        "number",
        "mosaic",
        "blur",
        "blur_strength",
        "eraser",
        "highlighter",
    ];
    const STD_KEYS: [&str; 3] = ["min", "max", "default"];
    const BLUR_KEYS: [&str; 6] = [
        "min",
        "max",
        "default",
        "strength_min",
        "strength_max",
        "strength_default",
    ];

    let Some(tools_value) = table.get("tools") else {
        return Ok(ToolsConfig::default());
    };
    let tools_table = tools_value
        .as_table()
        .ok_or_else(|| format!("配置 {} 的 [tools] 必须是配置表", path.display()))?;
    for key in tools_table.keys() {
        if !VALID_TOOLS.contains(&key.as_str()) {
            return Err(format!(
                "配置 {} 的 [tools.{key}] 不是受支持的工具名（支持：{}）",
                path.display(),
                VALID_TOOLS.join(", ")
            ));
        }
    }

    let mut config = ToolsConfig::default();
    if let Some(shape_table) = tool_subtable(tools_table, path, "shape")? {
        let shape_base = parse_tool_range(
            shape_table,
            path,
            "shape",
            config.rectangle,
            ("min", "max", "default"),
            MAX_TOOL_PIXEL,
            &STD_KEYS,
        )?;
        config.rectangle = shape_base;
        config.square = shape_base;
        config.circle = shape_base;
        config.line = shape_base;
        config.arrow = shape_base;
    }

    let slots: [(&str, &mut ToolSizeConfig); 11] = [
        ("rectangle", &mut config.rectangle),
        ("square", &mut config.square),
        ("circle", &mut config.circle),
        ("line", &mut config.line),
        ("arrow", &mut config.arrow),
        ("pen", &mut config.pen),
        ("text", &mut config.text),
        ("number", &mut config.number),
        ("mosaic", &mut config.mosaic),
        ("eraser", &mut config.eraser),
        ("highlighter", &mut config.highlighter),
    ];
    for (name, target) in slots {
        if let Some(sub) = tool_subtable(tools_table, path, name)? {
            *target = parse_tool_range(
                sub,
                path,
                name,
                *target,
                ("min", "max", "default"),
                MAX_TOOL_PIXEL,
                &STD_KEYS,
            )?;
        }
    }
    if let Some(sub) = tool_subtable(tools_table, path, "blur")? {
        config.blur = parse_tool_range(
            sub,
            path,
            "blur",
            config.blur,
            ("min", "max", "default"),
            MAX_TOOL_PIXEL,
            &BLUR_KEYS,
        )?;
        config.blur_strength = parse_tool_range(
            sub,
            path,
            "blur",
            config.blur_strength,
            ("strength_min", "strength_max", "strength_default"),
            MAX_BLUR_STRENGTH,
            &BLUR_KEYS,
        )?;
    }
    if let Some(sub) = tool_subtable(tools_table, path, "blur_strength")? {
        config.blur_strength = parse_tool_range(
            sub,
            path,
            "blur_strength",
            config.blur_strength,
            ("min", "max", "default"),
            MAX_BLUR_STRENGTH,
            &STD_KEYS,
        )?;
    }

    Ok(config)
}

struct SavePaths {
    home: Option<PathBuf>,
    config: Option<PathBuf>,
    env_save_dir: Option<PathBuf>,
    pictures: Option<PathBuf>,
    cwd: PathBuf,
}

impl SavePaths {
    fn from_env() -> Result<Self, String> {
        let home = nonempty_env_path("HOME");
        Ok(Self {
            home,
            config: default_config_path(),
            env_save_dir: nonempty_env_path("BABRY_SAVE_DIR"),
            pictures: nonempty_env_path("XDG_PICTURES_DIR"),
            cwd: env::current_dir().map_err(|error| format!("读取当前目录失败: {error}"))?,
        })
    }

    fn resolve(&self, cli_dir: Option<&Path>) -> Result<PathBuf, String> {
        let path = if let Some(path) = cli_dir.or(self.env_save_dir.as_deref()) {
            expand_path(path, self.home.as_deref(), &self.cwd)?
        } else if let Some((path, base)) = self.read_config()? {
            // 配置中的相对路径以配置文件目录为基准，不受快捷键/后台的工作目录影响。
            expand_path(&path, self.home.as_deref(), &base)?
        } else {
            let pictures = self
                .pictures
                .clone()
                .or_else(|| self.home.as_ref().map(|home| home.join("Pictures")))
                .unwrap_or_else(|| self.cwd.clone());
            expand_path(&pictures, self.home.as_deref(), &self.cwd)?
        };
        match fs::metadata(&path) {
            Ok(metadata) if !metadata.is_dir() => {
                return Err(format!("保存路径不是目录: {}", path.display()));
            }
            Ok(_) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(format!("无法访问保存目录 {}: {error}", path.display())),
        }
        // 选择或取消截图不创建目录，真正导出时才按需创建。
        Ok(path)
    }

    fn read_config(&self) -> Result<Option<(PathBuf, PathBuf)>, String> {
        let Some(table) = read_config_table(self.config.as_deref())? else {
            return Ok(None);
        };
        let path = self
            .config
            .as_ref()
            .expect("config path present when table was loaded");
        let Some(value) = table.get("save_dir") else {
            return Ok(None);
        };
        let directory = value
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("配置 {} 的 save_dir 必须是非空字符串", path.display()))?;
        Ok(Some((
            directory.into(),
            path.parent()
                .expect("config file has a directory")
                .to_path_buf(),
        )))
    }
}

fn nonempty_env_path(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn expand_path(path: &Path, home: Option<&Path>, base: &Path) -> Result<PathBuf, String> {
    if path.as_os_str().is_empty() {
        return Err("保存目录不能为空".into());
    }
    let relative_home = ["~", "$HOME", "${HOME}"]
        .iter()
        .find_map(|prefix| path.strip_prefix(prefix).ok());
    let path = if let Some(rest) = relative_home {
        home.ok_or("保存目录使用了主目录缩写，但 HOME 未设置")?
            .join(rest)
    } else {
        path.to_path_buf()
    };
    Ok(if path.is_absolute() {
        path
    } else {
        base.join(path)
    })
}

/// 为保存、复制和贴图统一生成路径。创建失败会交给界面报告，不悄悄切到其他目录。
pub fn output_path(directory: &Path) -> Result<PathBuf, String> {
    output_path_for(directory, ImageFormat::Png)
}

/// 按指定图片格式生成唯一命名的输出文件路径。
pub fn output_path_for(directory: &Path, format: ImageFormat) -> Result<PathBuf, String> {
    fs::create_dir_all(directory)
        .map_err(|error| format!("无法创建保存目录 {}: {error}", directory.display()))?;
    Ok(directory.join(format!("babry-{}.{}", timestamp_name(), format.ext())))
}

fn timestamp_name() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let millis = now.subsec_millis();
    let seconds = now.as_secs() as libc::time_t;
    // SAFETY: localtime_r 只写入调用方提供的 tm，线程安全。
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if !unsafe { libc::localtime_r(&seconds, &mut tm) }.is_null() {
        return format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}-{millis:03}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        );
    }
    // 时区数据不可用时退回 UTC。
    let seconds = now.as_secs();
    let (year, month, date) = civil_date((seconds / 86_400) as i64);
    format!(
        "{year:04}{month:02}{date:02}-{:02}{:02}{:02}-{millis:03}",
        (seconds / 3_600) % 24,
        (seconds / 60) % 60,
        seconds % 60
    )
}

// Howard Hinnant's public-domain Gregorian civil-date conversion.
fn civil_date(days_since_epoch: i64) -> (i64, i64, i64) {
    let z = days_since_epoch + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_format_defaults_to_png_and_validates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(
            read_save_format(Some(&path)).unwrap(),
            ImageFormat::Png
        );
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

    fn paths(root: &Path) -> SavePaths {
        SavePaths {
            home: Some(root.join("home")),
            config: Some(root.join("config/babry/config.toml")),
            env_save_dir: None,
            pictures: None,
            cwd: root.join("working"),
        }
    }

    #[test]
    fn priority_expansion_and_config_reload_are_independent_of_daemon_working_directory() {
        let root = tempfile::tempdir().unwrap();
        let mut paths = paths(root.path());
        assert_eq!(
            paths.resolve(None).unwrap(),
            root.path().join("home/Pictures")
        );
        paths.pictures = Some("$HOME/图片".into());
        assert_eq!(paths.resolve(None).unwrap(), root.path().join("home/图片"));
        let config = paths.config.as_ref().unwrap();
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(config, "save_dir = '~/截图 目录'\n").unwrap();
        assert_eq!(
            paths.resolve(None).unwrap(),
            root.path().join("home/截图 目录")
        );
        fs::write(config, "save_dir = 'relative-shots'\n").unwrap();
        assert_eq!(
            paths.resolve(None).unwrap(),
            root.path().join("config/babry/relative-shots")
        );
        paths.env_save_dir = Some("${HOME}/env".into());
        assert_eq!(paths.resolve(None).unwrap(), root.path().join("home/env"));
        assert_eq!(
            paths.resolve(Some(Path::new("cli-shots"))).unwrap(),
            root.path().join("working/cli-shots")
        );
        assert!(
            !root.path().join("working/cli-shots").exists(),
            "resolving a path created a directory before export"
        );
    }

    #[test]
    fn malformed_config_or_invalid_directory_reports_an_error_but_cli_can_override() {
        let root = tempfile::tempdir().unwrap();
        let paths = paths(root.path());
        let config = paths.config.as_ref().unwrap();
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        for content in ["save_dir = 42", "save_dir = ''", "save_dir = ["] {
            fs::write(config, content).unwrap();
            assert!(
                paths.resolve(None).is_err(),
                "accepted invalid config: {content}"
            );
            assert!(paths.resolve(Some(root.path())).is_ok());
        }
        let file = root.path().join("existing-file");
        fs::write(&file, "not a directory").unwrap();
        assert!(paths.resolve(Some(&file)).is_err());
        assert!(output_path(&file).is_err());
        assert!(paths.resolve(Some(Path::new(""))).is_err());
        assert!(expand_path(Path::new("~/shots"), None, root.path()).is_err());
    }

    #[test]
    fn exports_create_missing_directories_and_keep_png_extension() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("new/截图");
        let output = output_path(&directory).unwrap();
        assert!(directory.is_dir());
        assert_eq!(output.parent(), Some(directory.as_path()));
        assert_eq!(output.extension().unwrap(), "png");
    }

    #[test]
    fn niri_config_parses_auto_numeric_include_border_and_ignores_unknown_keys() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("config.toml");
        assert_eq!(
            read_niri_config(Some(&config_path)).unwrap(),
            NiriConfig::default()
        );

        fs::write(
            &config_path,
            "selection_mode = 'zebry'\nsave_dir = '~/Shots'\n",
        )
        .unwrap();
        assert_eq!(
            read_niri_config(Some(&config_path)).unwrap(),
            NiriConfig::default()
        );

        fs::write(
            &config_path,
            "selection_mode = 'zebry'\n[niri]\nborder_width = 6\ninclude_border = false\nextra = 1\n",
        )
        .unwrap();
        assert_eq!(
            read_niri_config(Some(&config_path)).unwrap(),
            NiriConfig {
                border_width: NiriBorderWidth::LogicalPx(6.0),
                include_border: false,
            }
        );

        fs::write(
            &config_path,
            "[niri]\nborder_width = 2.5\ninclude_border = true\n",
        )
        .unwrap();
        assert_eq!(
            read_niri_config(Some(&config_path)).unwrap(),
            NiriConfig {
                border_width: NiriBorderWidth::LogicalPx(2.5),
                include_border: true,
            }
        );

        fs::write(&config_path, "[niri]\nborder_width = 'auto'\n").unwrap();
        assert_eq!(
            read_niri_config(Some(&config_path)).unwrap(),
            NiriConfig::default()
        );

        for invalid in [
            "niri = 1",
            "[niri]\nborder_width = -1",
            "[niri]\nborder_width = 'wide'",
            "[niri]\ninclude_border = 'yes'",
        ] {
            fs::write(&config_path, invalid).unwrap();
            assert!(
                read_niri_config(Some(&config_path)).is_err(),
                "accepted invalid niri config: {invalid}"
            );
        }
    }

    #[test]
    fn ocr_autostart_defaults_on_and_honors_legacy_choices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        for (settings, expected) in [
            ("", true),
            ("autostart = true", true),
            ("autostart = false", false),
            ("background = false", false),
            ("background = true\nautostart = false", false),
            ("autostart = true\nbackground = false", true),
        ] {
            fs::write(&path, format!("[ocr]\ncommand = 'reader'\n{settings}")).unwrap();
            let config = read_ocr_config(Some(&path), None).unwrap();
            assert_eq!(config.autostart, expected, "{settings}");
            assert!(config.is_available());
            assert_eq!(config.timeout_ms, 3_000);
        }
    }

    #[test]
    fn ocr_config_is_hidden_by_default_and_validates_backends() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let config_path = root.path().join("config/babry/config.toml");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();

        assert!(
            !read_ocr_config(Some(&config_path), Some(&home))
                .unwrap()
                .is_available()
        );

        fs::write(&config_path, "save_dir = '~/Shots'\n").unwrap();
        assert!(
            !read_ocr_config(Some(&config_path), Some(&home))
                .unwrap()
                .is_available()
        );

        fs::write(
            &config_path,
            "[ocr]\ncommand = ['~/bin/ocr.sh', '{image}']\ninput = 'file'\nformat = 'json'\ntimeout_ms = 5000\nafter_copy = 'close'\n",
        )
        .unwrap();
        let parsed = read_ocr_config(Some(&config_path), Some(&home)).unwrap();
        assert!(parsed.is_available());
        assert_eq!(
            parsed.command,
            Some(OcrCommand::Args(vec![
                home.join("bin/ocr.sh").to_string_lossy().into_owned(),
                "{image}".into(),
            ]))
        );
        assert_eq!(parsed.format, OcrFormat::Json);
        assert_eq!(parsed.timeout_ms, 5000);
        assert_eq!(parsed.after_copy, OcrAfterCopy::Close);

        fs::write(
            &config_path,
            "[ocr]\nenabled = false\ncommand = 'tesseract {image} stdout'\n",
        )
        .unwrap();
        assert!(
            !read_ocr_config(Some(&config_path), Some(&home))
                .unwrap()
                .is_available()
        );

        fs::write(
            &config_path,
            "[ocr]\nsocket = './ocr.sock'\ninput = 'stdin'\n",
        )
        .unwrap();
        let sock_cfg = read_ocr_config(Some(&config_path), Some(&home)).unwrap();
        assert!(sock_cfg.is_available());
        assert_eq!(
            sock_cfg.socket,
            Some(root.path().join("config/babry/ocr.sock"))
        );

        for invalid in [
            "ocr = 1",
            "[ocr]\nautostart = 'false'",
            "[ocr]\nbackground = 0",
            "[ocr]\nenabled = true",
            "[ocr]\ncommand = []",
            "[ocr]\ncommand = 'ocr'\nsocket = '/tmp/a.sock'",
            "[ocr]\ncommand = 'ocr'\ninput = 'pipe'",
            "[ocr]\ncommand = 'ocr'\nformat = 'xml'",
            "[ocr]\ncommand = 'ocr'\ntimeout_ms = 0",
            "[ocr]\ncommand = 'ocr'\nafter_copy = 'exit'",
        ] {
            fs::write(&config_path, invalid).unwrap();
            assert!(
                read_ocr_config(Some(&config_path), Some(&home)).is_err(),
                "accepted invalid ocr config: {invalid}"
            );
        }
    }

    #[test]
    fn ocr_mirrors_parse_and_reject_invalid_values() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let config_path = root.path().join("config.toml");

        assert_eq!(
            read_ocr_config(Some(&config_path), Some(&home))
                .unwrap()
                .mirrors,
            OcrMirrors::default()
        );

        fs::write(
            &config_path,
            "[ocr]\npip_mirror = '  '\npytorch_mirror = ''\nhf_mirror = '   '\n",
        )
        .unwrap();
        assert_eq!(
            read_ocr_config(Some(&config_path), Some(&home))
                .unwrap()
                .mirrors,
            OcrMirrors::default()
        );

        fs::write(
            &config_path,
            "[ocr]\npip_mirror = ' https://pypi.tuna.tsinghua.edu.cn/simple '\npytorch_mirror = 'https://mirror.nju.edu.cn/pytorch/whl'\nhf_mirror = 'https://hf-mirror.com'\n",
        )
        .unwrap();
        assert_eq!(
            read_ocr_config(Some(&config_path), Some(&home))
                .unwrap()
                .mirrors,
            OcrMirrors {
                pip: Some("https://pypi.tuna.tsinghua.edu.cn/simple".into()),
                pytorch: Some("https://mirror.nju.edu.cn/pytorch/whl".into()),
                hf: Some("https://hf-mirror.com".into()),
            }
        );

        for invalid in [
            "[ocr]\npip_mirror = 7",
            "[ocr]\npytorch_mirror = true",
            "[ocr]\npip_mirror = 'http://pypi.tuna.tsinghua.edu.cn/simple'",
            "[ocr]\nhf_mirror = 'https://hf-mirror.com extra'",
            "[ocr]\npip_mirror = \"https://example.com\\nline2\"",
        ] {
            fs::write(&config_path, invalid).unwrap();
            assert!(
                read_ocr_config(Some(&config_path), Some(&home)).is_err(),
                "accepted invalid ocr mirror config: {invalid}"
            );
        }
    }

    #[test]
    fn tools_config_parses_ranges_defaults_shape_fallback_and_validates_bounds() {
        let root = tempfile::tempdir().unwrap();
        let config_path = root.path().join("babry/config.toml");
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();

        assert_eq!(
            read_tools_config(Some(&config_path)).unwrap(),
            ToolsConfig::default()
        );

        fs::write(
            &config_path,
            r#"
[tools.shape]
min = 2
max = 32
default = 3

[tools.arrow]
default = 5

[tools.pen]
min = 8
max = 128

[tools.text]
min = 8
max = 120
default = 28

[tools.number]
min = 10
max = 48
default = 20

[tools.mosaic]
max = 160
default = 16

[tools.blur]
min = 6
max = 180
default = 24
strength_min = 2
strength_max = 30
strength_default = 12

[tools.eraser]
max = 200
default = 24

[tools.highlighter]
min = 2
max = 20
default = 6
"#,
        )
        .unwrap();
        let parsed = read_tools_config(Some(&config_path)).unwrap();
        assert_eq!(parsed.rectangle, ToolSizeConfig::new(2, 32, 3));
        assert_eq!(parsed.square, ToolSizeConfig::new(2, 32, 3));
        assert_eq!(parsed.circle, ToolSizeConfig::new(2, 32, 3));
        assert_eq!(parsed.line, ToolSizeConfig::new(2, 32, 3));
        assert_eq!(parsed.arrow, ToolSizeConfig::new(2, 32, 5));
        // pen 默认未显式指定时自动夹到新的 [min, max] 范围内
        assert_eq!(parsed.pen, ToolSizeConfig::new(8, 128, 8));
        assert_eq!(parsed.text, ToolSizeConfig::new(8, 120, 28));
        assert_eq!(parsed.number, ToolSizeConfig::new(10, 48, 20));
        assert_eq!(parsed.mosaic, ToolSizeConfig::new(1, 160, 16));
        assert_eq!(parsed.blur, ToolSizeConfig::new(6, 180, 24));
        assert_eq!(parsed.blur_strength, ToolSizeConfig::new(2, 30, 12));
        assert_eq!(parsed.eraser, ToolSizeConfig::new(1, 200, 24));
        assert_eq!(parsed.highlighter, ToolSizeConfig::new(2, 20, 6));

        for invalid in [
            "tools = 1",
            "[tools.unknown]\ndefault = 4",
            "[tools.pen]\nfoo = 4",
            "[tools.pen]\nmin = 0",
            "[tools.pen]\nmax = 2000",
            "[tools.pen]\nmin = 20\nmax = 10",
            "[tools.pen]\nmin = 4\nmax = 20\ndefault = 2",
            "[tools.pen]\nmin = 4\nmax = 20\ndefault = 25",
            "[tools.blur]\nstrength_max = 100",
            "[tools.blur]\nstrength_min = 10\nstrength_max = 5",
        ] {
            fs::write(&config_path, invalid).unwrap();
            assert!(
                read_tools_config(Some(&config_path)).is_err(),
                "accepted invalid tools config: {invalid}"
            );
        }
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
}
