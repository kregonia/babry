//! 主题外挂包（HUD `.so` 与 Console 可执行程序）发现与解析。
//!
//! 主题按包组织在 `themes/<theme-id>/` 目录下，可通过可选的 `theme.toml`
//! 声明名称、描述、HUD 动态库与控制台程序路径。
use serde_json::json;
use std::{
    collections::BTreeMap,
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub const DEFAULT_THEME_ID: &str = "default";
pub const DEFAULT_THEME_NAME: &str = "默认主题";
pub const DEFAULT_HUD_FILE: &str = "libbabry_hud.so";
const DEFAULT_CONSOLE_CANDIDATES: &[&str] = &["console", "babry-console", "babry-gui"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeInfo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub hud_lib: Option<PathBuf>,
    pub console_bin: Option<PathBuf>,
    pub builtin: bool,
}

impl ThemeInfo {
    pub fn to_json_value(&self) -> serde_json::Value {
        json!({
            "id": self.id,
            "name": self.name,
            "description": self.description,
            "hud_lib": self.hud_lib.as_ref().map(|p| p.display().to_string()),
            "console_bin": self.console_bin.as_ref().map(|p| p.display().to_string()),
            "builtin": self.builtin,
        })
    }
}

/// 返回系统所有可用主题；`default` 始终排在第一位。
pub fn list_themes() -> Vec<ThemeInfo> {
    list_themes_in(&search_dirs())
}

pub fn find_theme(id: &str) -> Option<ThemeInfo> {
    find_theme_in(&search_dirs(), id)
}

pub fn find_theme_in(dirs: &[PathBuf], id: &str) -> Option<ThemeInfo> {
    let validated = crate::config::validate_theme_id(id).ok()?;
    if validated != id {
        return None;
    }
    let mut found: Option<ThemeInfo> = None;
    for dir in dirs {
        let candidate = dir.join(&validated);
        if !candidate.is_dir() {
            continue;
        }
        if let Some(info) = scan_theme_dir(&validated, &candidate) {
            match &mut found {
                None => found = Some(info),
                Some(existing) => {
                    if existing.hud_lib.is_none() {
                        existing.hud_lib = info.hud_lib;
                    }
                    if existing.console_bin.is_none() {
                        existing.console_bin = info.console_bin;
                    }
                    if existing.description.is_none() {
                        existing.description = info.description;
                    }
                }
            }
        }
    }
    if found.is_some() {
        return found;
    }
    (id == DEFAULT_THEME_ID).then(|| default_builtin_theme())
}

fn default_builtin_theme() -> ThemeInfo {
    ThemeInfo {
        id: DEFAULT_THEME_ID.into(),
        name: DEFAULT_THEME_NAME.into(),
        description: Some("Babry 原生磨砂玻璃风格界面".into()),
        hud_lib: None,
        console_bin: sibling_gui_exe().ok().filter(|p| is_executable_file(p)),
        builtin: true,
    }
}

/// 解析指定主题应启动的 Console 可执行文件路径。
///
/// 若第三方主题只替换了 HUD 动态库、未提供独立控制台，则自动回退到 `"default"`
/// 主题的控制台或同目录下的 `babry-gui`。
pub fn resolve_console_exe(theme_id: &str) -> Result<PathBuf, String> {
    let dirs = search_dirs();
    if let Some(theme) = find_theme_in(&dirs, theme_id)
        && let Some(bin) = theme.console_bin
    {
        return Ok(bin);
    }
    if theme_id != DEFAULT_THEME_ID
        && let Some(default_theme) = find_theme_in(&dirs, DEFAULT_THEME_ID)
        && let Some(bin) = default_theme.console_bin
    {
        return Ok(bin);
    }
    sibling_gui_exe()
}

fn sibling_gui_exe() -> Result<PathBuf, String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    Ok(exe.with_file_name("babry-gui"))
}

fn push_exe_theme_dirs(dirs: &mut Vec<PathBuf>, exe: &Path) {
    let Some(bin_dir) = exe.parent() else {
        return;
    };
    let mut push = |p: PathBuf| {
        if !dirs.contains(&p) {
            dirs.push(p);
        }
    };
    push(bin_dir.join("themes"));
    if let Some(prefix_dir) = bin_dir.parent() {
        // 第三方或独立主题控制台通常位于 <prefix>/themes/<id>/console，直接纳入兄弟主题目录。
        if prefix_dir.file_name().is_some_and(|n| n == "themes") {
            push(prefix_dir.to_path_buf());
        }
        push(prefix_dir.join("themes"));
        push(prefix_dir.join("share/babry/themes"));
    }
}

pub fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(raw) = env::var("BABRY_THEME_DIR") {
        for part in raw.split(':') {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                dirs.push(PathBuf::from(trimmed));
            }
        }
    }
    let home = env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    if let Some(xdg_cfg) = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home.as_ref().map(|h| h.join(".config")))
    {
        dirs.push(xdg_cfg.join("babry/themes"));
    }
    if let Some(xdg_data) = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home.as_ref().map(|h| h.join(".local/share")))
    {
        dirs.push(xdg_data.join("babry/themes"));
    }
    if let Some(babry_exe) = env::var_os("BABRY_EXE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        push_exe_theme_dirs(&mut dirs, &babry_exe);
    }
    if let Ok(exe) = env::current_exe() {
        push_exe_theme_dirs(&mut dirs, &exe);
    }
    dirs.push(PathBuf::from("/usr/local/share/babry/themes"));
    dirs.push(PathBuf::from("/usr/share/babry/themes"));
    dirs.push(PathBuf::from("/usr/lib/babry/themes"));
    dirs
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    meta.permissions().mode() & 0o111 != 0
}

fn is_regular_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file())
}

fn resolve_relative_in_theme(root: &Path, rel: &str) -> Option<PathBuf> {
    let rel_path = Path::new(rel);
    if rel_path.is_absolute()
        || rel_path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    Some(root.join(rel_path))
}

fn scan_theme_dir(id: &str, dir: &Path) -> Option<ThemeInfo> {
    let manifest_path = dir.join("theme.toml");
    let has_manifest = is_regular_file(&manifest_path);
    let table = if has_manifest {
        let text = fs::read_to_string(&manifest_path).ok()?;
        text.parse::<toml::Table>().ok()
    } else {
        None
    };

    let mut name = if id == DEFAULT_THEME_ID {
        DEFAULT_THEME_NAME.to_string()
    } else {
        id.to_string()
    };
    let mut description = None;
    let mut hud_rel = DEFAULT_HUD_FILE.to_string();
    let mut console_rel: Option<String> = None;

    if let Some(table) = &table {
        if let Some(val) = table.get("name").and_then(toml::Value::as_str)
            && !val.trim().is_empty()
        {
            name = val.trim().to_string();
        }
        if let Some(val) = table.get("description").and_then(toml::Value::as_str)
            && !val.trim().is_empty()
        {
            description = Some(val.trim().to_string());
        }
        if let Some(val) = table.get("hud").and_then(toml::Value::as_str)
            && !val.trim().is_empty()
        {
            hud_rel = val.trim().to_string();
        }
        if let Some(val) = table.get("console").and_then(toml::Value::as_str)
            && !val.trim().is_empty()
        {
            console_rel = Some(val.trim().to_string());
        }
    }

    let hud_lib = resolve_relative_in_theme(dir, &hud_rel).filter(|p| is_regular_file(p));
    let console_bin = if let Some(rel) = console_rel {
        resolve_relative_in_theme(dir, &rel).filter(|p| is_executable_file(p))
    } else {
        DEFAULT_CONSOLE_CANDIDATES
            .iter()
            .map(|c| dir.join(c))
            .find(|p| is_executable_file(p))
    };

    if !has_manifest && hud_lib.is_none() && console_bin.is_none() {
        return None;
    }

    Some(ThemeInfo {
        id: id.to_string(),
        name,
        description,
        hud_lib,
        console_bin,
        builtin: id == DEFAULT_THEME_ID,
    })
}

pub fn list_themes_in(dirs: &[PathBuf]) -> Vec<ThemeInfo> {
    let mut found: BTreeMap<String, ThemeInfo> = BTreeMap::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut children: Vec<_> = entries.flatten().collect();
        children.sort_by_key(|e| e.file_name());
        for entry in children {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(raw_id) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Ok(id) = crate::config::validate_theme_id(&raw_id) else {
                continue;
            };
            if id != raw_id {
                continue;
            }
            if let Some(info) = scan_theme_dir(&id, &path) {
                match found.get_mut(&id) {
                    None => {
                        found.insert(id, info);
                    }
                    Some(existing) => {
                        // 高优先级目录中若缺失某个文件（如只覆写 hud），允许补齐低优先级目录提供的 console。
                        if existing.hud_lib.is_none() {
                            existing.hud_lib = info.hud_lib;
                        }
                        if existing.console_bin.is_none() {
                            existing.console_bin = info.console_bin;
                        }
                        if existing.description.is_none() {
                            existing.description = info.description;
                        }
                    }
                }
            }
        }
    }

    let default_theme = found
        .remove(DEFAULT_THEME_ID)
        .unwrap_or_else(default_builtin_theme);

    let mut result = Vec::with_capacity(1 + found.len());
    result.push(default_theme);
    result.extend(found.into_values());
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch_exe(path: &Path) {
        fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
        let mut perms = fs::metadata(path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(path, perms).unwrap();
    }

    #[test]
    fn discovers_themes_with_priority_and_console_fallback() {
        let high = tempfile::tempdir().unwrap();
        let low = tempfile::tempdir().unwrap();

        let low_default = low.path().join("default");
        fs::create_dir_all(&low_default).unwrap();
        touch_exe(&low_default.join("console"));
        fs::write(low_default.join("libbabry_hud.so"), b"stub-so").unwrap();

        let high_custom = high.path().join("minimal");
        fs::create_dir_all(&high_custom).unwrap();
        fs::write(
            high_custom.join("theme.toml"),
            "name = \"极简锐利\"\ndescription = \"直角主题\"\nhud = \"custom.so\"\n",
        )
        .unwrap();
        fs::write(high_custom.join("custom.so"), b"stub-custom").unwrap();

        let low_minimal = low.path().join("minimal");
        fs::create_dir_all(&low_minimal).unwrap();
        fs::write(low_minimal.join("theme.toml"), "name = \"旧名字\"\n").unwrap();

        // 合法目录下无 manifest 且无二进制时应被忽略。
        fs::create_dir_all(high.path().join("empty-dir")).unwrap();

        let dirs = [high.path().to_path_buf(), low.path().to_path_buf()];
        let list = list_themes_in(&dirs);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "default");
        assert!(list[0].builtin);
        assert_eq!(list[1].id, "minimal");
        assert_eq!(list[1].name, "极简锐利");
        assert_eq!(list[1].hud_lib, Some(high_custom.join("custom.so")));
        assert_eq!(list[1].console_bin, None);

        // 定向查找结果必须与全量扫描一致，且拒绝非法路径穿越 ID。
        assert_eq!(find_theme_in(&dirs, "default"), Some(list[0].clone()));
        assert_eq!(find_theme_in(&dirs, "minimal"), Some(list[1].clone()));
        assert_eq!(find_theme_in(&dirs, "missing"), None);
        assert_eq!(find_theme_in(&dirs, "../etc"), None);
        assert_eq!(
            find_theme_in(&dirs, "default").and_then(|t| t.console_bin),
            Some(low_default.join("console"))
        );
    }

    #[test]
    fn default_theme_always_present_even_without_dirs() {
        let list = list_themes_in(&[]);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "default");
        assert!(list[0].builtin);
    }

    #[test]
    fn theme_console_exe_discovers_sibling_themes() {
        let mut dirs = Vec::new();
        push_exe_theme_dirs(&mut dirs, Path::new("/opt/babry/themes/snipaste/console"));
        assert!(dirs.contains(&PathBuf::from("/opt/babry/themes")));

        let mut host_dirs = Vec::new();
        push_exe_theme_dirs(&mut host_dirs, Path::new("/opt/babry/babry"));
        assert!(host_dirs.contains(&PathBuf::from("/opt/babry/themes")));
    }
}
