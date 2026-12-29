//! OCR 外部命令 / Socket / 镜像源与自启动配置解析。
use super::{
    default_config_path,
    path::{expand_path, nonempty_env_path},
    read_config_table,
};
use std::path::{Path, PathBuf};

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

fn read_ocr_config(path: Option<&Path>, home: Option<&Path>) -> Result<OcrConfig, String> {
    let Some(table) = read_config_table(path)? else {
        return Ok(OcrConfig::default());
    };
    parse_ocr_config(path.unwrap(), &table, home)
}

pub(super) fn parse_ocr_config(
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
    )
    .map_err(|e| format!("[ocr] {e}"))?;
    if let Some(enabled) = ocr_table.get("enabled") {
        config.enabled = Some(enabled.as_bool().ok_or_else(|| {
            format!(
                "配置 {} 的 ocr.enabled 必须是布尔值（true 或 false）",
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
}
