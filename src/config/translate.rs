//! 翻译外部命令 / Socket / 语言列表 / 镜像源与自动翻译配置解析。
use super::{
    default_config_path,
    ocr::{OcrCommand, OcrMirrors},
    path::{expand_path, nonempty_env_path},
    read_config_table,
};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

/// 内置常用语言列表（BCP 47 代码与显示名称）。
pub const DEFAULT_LANGUAGES: &[(&str, &str)] = &[
    ("zh-CN", "简体中文"),
    ("en", "English"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("zh-TW", "繁體中文"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("ru", "Русский"),
    ("es", "Español"),
];

/// 返回语言代码的完整显示名称。
pub fn language_label(code: &str) -> String {
    if code.eq_ignore_ascii_case("auto") {
        return "自动".into();
    }
    DEFAULT_LANGUAGES
        .iter()
        .find(|(c, _)| c.eq_ignore_ascii_case(code))
        .map_or_else(|| code.to_owned(), |(_, name)| (*name).to_owned())
}

/// 返回用于紧凑胶囊按钮的短标签。
pub fn language_short(code: &str) -> String {
    if code.eq_ignore_ascii_case("auto") {
        return "自动".into();
    }
    match code {
        "zh-CN" | "zh" | "zh-Hans" => "简体中文".into(),
        "zh-TW" | "zh-Hant" => "繁體中文".into(),
        "en" => "English".into(),
        "ja" => "日本語".into(),
        "ko" => "한국어".into(),
        "fr" => "Français".into(),
        "de" => "Deutsch".into(),
        "ru" => "Русский".into(),
        "es" => "Español".into(),
        other => other.to_owned(),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TranslateInput {
    #[default]
    Json,
    Text,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TranslateFormat {
    #[default]
    Auto,
    Json,
    Text,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslateConfig {
    /// 仅决定是否随 Babry 预热本地常驻模型。
    pub autostart: bool,
    /// OCR 完成后是否自动弹出翻译框并发起翻译；false 时显示手动触发按钮。
    pub auto_translate: bool,
    pub controls: Option<crate::ocr_worker::Controls>,
    pub enabled: Option<bool>,
    pub command: Option<OcrCommand>,
    pub socket: Option<PathBuf>,
    pub input: TranslateInput,
    pub format: TranslateFormat,
    pub timeout_ms: u64,
    pub source_lang: String,
    pub target_lang: String,
    pub languages: Vec<String>,
    pub mirrors: OcrMirrors,
}

impl Default for TranslateConfig {
    fn default() -> Self {
        Self {
            autostart: true,
            auto_translate: true,
            controls: None,
            enabled: None,
            command: None,
            socket: None,
            input: TranslateInput::Json,
            format: TranslateFormat::Auto,
            timeout_ms: 10_000,
            source_lang: "auto".into(),
            target_lang: "zh-CN".into(),
            languages: Vec::new(),
            mirrors: OcrMirrors::default(),
        }
    }
}

impl TranslateConfig {
    /// 默认隐藏翻译按钮与翻译框；仅当配置了命令或 socket 且未显式关闭时启用。
    pub fn is_available(&self) -> bool {
        self.enabled.unwrap_or(true) && (self.command.is_some() || self.socket.is_some())
    }

    /// 返回可用的目标语言列表（未自定义时使用 `DEFAULT_LANGUAGES`）。
    pub fn effective_languages(&self) -> Vec<String> {
        if self.languages.is_empty() {
            DEFAULT_LANGUAGES
                .iter()
                .map(|(code, _)| (*code).to_owned())
                .collect()
        } else {
            self.languages.clone()
        }
    }
}

/// 每次截图或打开工作台时读取 `[translate]` 配置。
pub fn resolve_translate_config() -> Result<TranslateConfig, String> {
    let home = nonempty_env_path("HOME");
    read_translate_config(default_config_path().as_deref(), home.as_deref())
}

fn read_translate_config(path: Option<&Path>, home: Option<&Path>) -> Result<TranslateConfig, String> {
    let Some(table) = read_config_table(path)? else {
        return Ok(TranslateConfig::default());
    };
    parse_translate_config(path.unwrap(), &table, home)
}

fn validate_lang(field: &str, raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 32 || trimmed.chars().any(char::is_control) {
        return Err(format!("{field} 必须是有效的语言代码"));
    }
    Ok(trimmed.to_owned())
}

pub(super) fn parse_translate_config(
    path: &Path,
    table: &toml::Table,
    home: Option<&Path>,
) -> Result<TranslateConfig, String> {
    let Some(val) = table.get("translate") else {
        return Ok(TranslateConfig::default());
    };
    let t = val
        .as_table()
        .ok_or_else(|| format!("配置 {} 的 [translate] 必须是配置表", path.display()))?;
    let base = path.parent().expect("config file has a directory");
    let mut config = TranslateConfig::default();

    if let Some(v) = t.get("autostart") {
        config.autostart = v
            .as_bool()
            .ok_or_else(|| "translate.autostart 必须是布尔值".to_string())?;
    }
    if let Some(v) = t.get("auto_translate") {
        config.auto_translate = v
            .as_bool()
            .ok_or_else(|| "translate.auto_translate 必须是布尔值".to_string())?;
    }
    let field = |name| -> Result<Option<&str>, String> {
        t.get(name)
            .map(|val| {
                val.as_str()
                    .ok_or_else(|| format!("translate.{name} 必须是字符串"))
            })
            .transpose()
    };
    config.controls = crate::ocr_worker::Controls::parse(
        field("start_command")?,
        field("kill_command")?,
        field("status_command")?,
    )
    .map_err(|e| format!("[translate] {e}"))?;
    if let Some(enabled) = t.get("enabled") {
        config.enabled = Some(
            enabled
                .as_bool()
                .ok_or_else(|| format!("配置 {} 的 translate.enabled 必须是布尔值", path.display()))?,
        );
    }
    if let Some(command_value) = t.get("command") {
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
                                "配置 {} 的 translate.command 数组元素必须是非空字符串",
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
                    "配置 {} 的 translate.command 必须是非空字符串或非空字符串数组",
                    path.display()
                ));
            }
        });
    }
    if let Some(socket_value) = t.get("socket") {
        let raw = socket_value
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("配置 {} 的 translate.socket 必须是非空字符串", path.display()))?;
        config.socket = Some(expand_path(Path::new(raw), home, base)?);
    }
    if config.command.is_some() && config.socket.is_some() {
        return Err(format!(
            "配置 {} 的 [translate] 不能同时设置 command 和 socket",
            path.display()
        ));
    }
    if config.enabled == Some(true) && config.command.is_none() && config.socket.is_none() {
        return Err(format!(
            "配置 {} 启用了 [translate]，但未设置 command 或 socket",
            path.display()
        ));
    }
    if let Some(input_value) = t.get("input") {
        config.input = match input_value.as_str() {
            Some("json") => TranslateInput::Json,
            Some("text") => TranslateInput::Text,
            _ => return Err("translate.input 必须为 json 或 text".into()),
        };
    }
    if let Some(format_value) = t.get("format") {
        config.format = match format_value.as_str() {
            Some("auto") => TranslateFormat::Auto,
            Some("json") => TranslateFormat::Json,
            Some("text") => TranslateFormat::Text,
            _ => return Err("translate.format 必须为 auto、json 或 text".into()),
        };
    }
    if let Some(timeout_value) = t.get("timeout_ms") {
        let ms = timeout_value
            .as_integer()
            .filter(|value| (100..=300_000).contains(value))
            .ok_or("translate.timeout_ms 必须是 100..=300000 之间的整数")?;
        config.timeout_ms = ms as u64;
    }
    if let Some(src) = field("source_lang")? {
        config.source_lang = validate_lang("translate.source_lang", src)?;
    }
    if let Some(dst) = field("target_lang")? {
        config.target_lang = validate_lang("translate.target_lang", dst)?;
    }
    if let Some(langs_val) = t.get("languages") {
        let items = langs_val
            .as_array()
            .ok_or("translate.languages 必须是字符串数组")?;
        let mut langs = Vec::with_capacity(items.len());
        for item in items {
            let s = item
                .as_str()
                .ok_or("translate.languages 元素必须是字符串")?;
            let valid = validate_lang("translate.languages", s)?;
            if !langs.iter().any(|x: &String| x == &valid) {
                langs.push(valid);
            }
        }
        config.languages = langs;
    }
    for (key, slot) in [
        ("pip_mirror", &mut config.mirrors.pip),
        ("pytorch_mirror", &mut config.mirrors.pytorch),
        ("hf_mirror", &mut config.mirrors.hf),
    ] {
        if let Some(raw) = field(key)? {
            *slot = OcrMirrors::parse_mirror_url(&format!("translate.{key}"), raw)?;
        }
    }
    Ok(config)
}

/// 将用户在翻译浮层中切换的目标语言写回默认 `config.toml` 的 `[translate].target_lang`。
pub fn persist_translate_target_lang(lang: &str) -> Result<(), String> {
    let Some(path) = default_config_path() else {
        return Ok(());
    };
    persist_translate_target_lang_at(&path, lang)
}

fn persist_translate_target_lang_at(path: &Path, lang: &str) -> Result<(), String> {
    let valid = validate_lang("translate.target_lang", lang)?;
    let target = match fs::symlink_metadata(path) {
        Ok(m) if m.is_symlink() => return Ok(()),
        Ok(_) => path,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let raw = fs::read_to_string(target).map_err(|e| e.to_string())?;
    let updated = patch_section_string(&raw, "translate", "target_lang", &valid);
    // 二次校验生成后的 TOML 语法合法再原子替换。
    let _: toml::Table = updated
        .parse()
        .map_err(|e| format!("更新 translate.target_lang 失败: {e}"))?;
    let parent = target.parent().ok_or("配置缺少父目录")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(updated.as_bytes())
        .map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(target).map_err(|e| e.error.to_string())?;
    Ok(())
}

fn patch_section_string(source: &str, section: &str, key: &str, value: &str) -> String {
    let header = format!("[{section}]");
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    let line_text = format!("{key} = \"{escaped}\"");
    let mut lines: Vec<String> = source.lines().map(str::to_owned).collect();
    let mut in_section = false;
    let mut section_end = None;
    for (idx, line) in lines.iter_mut().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_section {
                section_end = Some(idx);
                break;
            }
            if trimmed == header {
                in_section = true;
            }
            continue;
        }
        if in_section
            && !trimmed.starts_with('#')
            && let Some((k, _)) = trimmed.split_once('=')
            && k.trim() == key
        {
            *line = line_text;
            let mut out = lines.join("\n");
            if source.ends_with('\n') {
                out.push('\n');
            }
            return out;
        }
    }
    if in_section {
        let insert_at = section_end.unwrap_or(lines.len());
        lines.insert(insert_at, line_text);
    } else {
        if !lines.is_empty() && !lines.last().is_some_and(String::is_empty) {
            lines.push(String::new());
        }
        lines.push(header);
        lines.push(line_text);
    }
    let mut out = lines.join("\n");
    if source.ends_with('\n') || out.is_empty() {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_validation_match_contract() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert!(!read_translate_config(Some(&path), None).unwrap().is_available());

        fs::write(
            &path,
            r#"
[translate]
command = ["translator", "--target", "{target}"]
auto_translate = false
source_lang = "en"
target_lang = "ja"
timeout_ms = 5000
languages = ["zh-CN", "en", "ja", "en"]
hf_mirror = "https://hf-mirror.com"
"#,
        )
        .unwrap();
        let cfg = read_translate_config(Some(&path), None).unwrap();
        assert!(cfg.is_available());
        assert!(!cfg.auto_translate);
        assert_eq!(cfg.source_lang, "en");
        assert_eq!(cfg.target_lang, "ja");
        assert_eq!(cfg.timeout_ms, 5000);
        assert_eq!(cfg.languages, vec!["zh-CN", "en", "ja"]);
        assert_eq!(cfg.mirrors.hf.as_deref(), Some("https://hf-mirror.com"));

        for invalid in [
            "[translate]\nenabled = true\n",
            "[translate]\ncommand = 'a'\nsocket = '/tmp/a.sock'\n",
            "[translate]\ntimeout_ms = 10\n",
            "[translate]\ninput = 'xml'\n",
            "[translate]\nformat = 'yaml'\n",
            "[translate]\nhf_mirror = 'http://insecure.example'\n",
        ] {
            fs::write(&path, invalid).unwrap();
            assert!(
                read_translate_config(Some(&path), None).is_err(),
                "accepted invalid translate config: {invalid}"
            );
        }
    }

    #[test]
    fn persist_target_lang_preserves_comments_and_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let original = "# 顶层注释\n[translate]\n# 内部注释\ncommand = [\"echo\"]\ntarget_lang = \"zh-CN\"\n\n[ocr]\nenabled = false\n";
        fs::write(&path, original).unwrap();
        persist_translate_target_lang_at(&path, "ja").unwrap();
        let updated = fs::read_to_string(&path).unwrap();
        assert!(updated.contains("# 顶层注释"));
        assert!(updated.contains("# 内部注释"));
        assert!(updated.contains("target_lang = \"ja\""));
        assert!(updated.contains("command = [\"echo\"]"));
        assert!(updated.contains("[ocr]"));
    }
}
