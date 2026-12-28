//! 配置文件路径、保存目录优先级展开与时间戳文件名生成。
use super::{gui::ImageFormat, read_config_table};
use std::{
    env, fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// 每次截图请求读取配置，后台运行期间修改默认目录也能在下次唤起生效。
pub fn resolve_save_dir(cli_dir: Option<&Path>) -> Result<PathBuf, String> {
    SavePaths::from_env()?.resolve(cli_dir)
}

/// CLI 与设置页共享同一套 XDG 路径规则。
pub fn default_config_path() -> Option<PathBuf> {
    let home = nonempty_env_path("HOME");
    nonempty_env_path("XDG_CONFIG_HOME")
        .filter(|path| path.is_absolute())
        .or_else(|| home.map(|home| home.join(".config")))
        .map(|base| base.join("babry/config.toml"))
}

pub(super) struct SavePaths {
    pub(super) home: Option<PathBuf>,
    pub(super) config: Option<PathBuf>,
    pub(super) env_save_dir: Option<PathBuf>,
    pictures: Option<PathBuf>,
    cwd: PathBuf,
}

impl SavePaths {
    pub(super) fn from_env() -> Result<Self, String> {
        let home = nonempty_env_path("HOME");
        Ok(Self {
            home,
            config: default_config_path(),
            env_save_dir: nonempty_env_path("BABRY_SAVE_DIR"),
            pictures: nonempty_env_path("XDG_PICTURES_DIR"),
            cwd: env::current_dir().map_err(|error| format!("读取当前目录失败: {error}"))?,
        })
    }

    pub(super) fn resolve(&self, cli_dir: Option<&Path>) -> Result<PathBuf, String> {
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
        let path = expand_date_placeholders(&path);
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

pub(super) fn nonempty_env_path(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub(super) fn expand_path(path: &Path, home: Option<&Path>, base: &Path) -> Result<PathBuf, String> {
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
    let now = SystemTime::now();
    let millis = now
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_millis();
    let (year, month, day, hour, minute, second) = local_date_time(now);
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}-{millis:03}")
}

/// 本地日期时间（年、月、日、时、分、秒）；时区数据不可用时退回 UTC。
fn local_date_time(now: SystemTime) -> (i64, i64, i64, i64, i64, i64) {
    let elapsed = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = elapsed.as_secs() as libc::time_t;
    // SAFETY: localtime_r 只写入调用方提供的 tm，线程安全。
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if !unsafe { libc::localtime_r(&seconds, &mut tm) }.is_null() {
        return (
            i64::from(tm.tm_year) + 1900,
            i64::from(tm.tm_mon) + 1,
            i64::from(tm.tm_mday),
            i64::from(tm.tm_hour),
            i64::from(tm.tm_min),
            i64::from(tm.tm_sec),
        );
    }
    let seconds = elapsed.as_secs();
    let (year, month, date) = civil_date((seconds / 86_400) as i64);
    (
        year,
        month,
        date,
        ((seconds / 3_600) % 24) as i64,
        ((seconds / 60) % 60) as i64,
        (seconds % 60) as i64,
    )
}

/// 展开保存目录中的日期占位符：%Y %y %m %d %H %M %S 与 %%（字面 %）。
/// 未知占位符保持原样，避免破坏路径中原有的 % 字符。
fn expand_date_placeholders(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if !text.contains('%') {
        return path.to_path_buf();
    }
    let (year, month, day, hour, minute, second) = local_date_time(SystemTime::now());
    expand_date_placeholders_with(text, year, month, day, hour, minute, second).into()
}

fn expand_date_placeholders_with(
    text: &str,
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('Y') => out.push_str(&format!("{year:04}")),
            Some('y') => out.push_str(&format!("{:02}", year.rem_euclid(100))),
            Some('m') => out.push_str(&format!("{month:02}")),
            Some('d') => out.push_str(&format!("{day:02}")),
            Some('H') => out.push_str(&format!("{hour:02}")),
            Some('M') => out.push_str(&format!("{minute:02}")),
            Some('S') => out.push_str(&format!("{second:02}")),
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    out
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
    fn save_dir_date_placeholders_expand_and_unknown_stay_literal() {
        assert_eq!(
            expand_date_placeholders_with(
                "~/Pictures/Screenshots/%Y-%m-%d/%H%M%S",
                2026, 12, 16, 11, 8, 9
            ),
            "~/Pictures/Screenshots/2026-12-16/110809"
        );
        assert_eq!(
            expand_date_placeholders_with("100%%/%y/%Q/%", 2026, 1, 2, 3, 4, 5),
            "100%/26/%Q/%"
        );
        assert_eq!(
            expand_date_placeholders_with("plain/path", 2026, 1, 2, 3, 4, 5),
            "plain/path"
        );
    }

    #[test]
    fn save_dir_from_config_expands_date_placeholders() {
        let root = tempfile::tempdir().unwrap();
        let paths = paths(root.path());
        let config = paths.config.as_ref().unwrap();
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(config, "save_dir = '~/Shots/%Y'\n").unwrap();
        let (year, ..) = local_date_time(SystemTime::now());
        assert_eq!(
            paths.resolve(None).unwrap(),
            root.path().join(format!("home/Shots/{year:04}"))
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
}
