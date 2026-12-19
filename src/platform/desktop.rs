//! 生成并自动安装桌面快捷方式（`.desktop`）与矢量应用图标，使 Babry 作为标准桌面应用出现在启动器中。
use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub const APP_ID: &str = "io.github.kregonia.Babry";
pub const ICON_SVG: &str = include_str!("../../docs/images/babry-mark.svg");

/// 按 Freedesktop Desktop Entry 规范转义 `Exec` 中的可执行文件路径。
pub fn escape_desktop_exec(path: &str) -> Result<String, String> {
    if path.contains('\n') || path.contains('\r') || path.contains('\0') {
        return Err("桌面快捷方式不支持带换行或空字符的可执行文件路径".into());
    }
    let mut escaped = String::with_capacity(path.len() + 4);
    for ch in path.chars() {
        match ch {
            '\\' | '"' | '`' | '$' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            '%' => escaped.push_str("%%"),
            _ => escaped.push(ch),
        }
    }
    Ok(escaped)
}

pub fn render_desktop_entry(exec_path: &Path) -> Result<String, String> {
    let raw = exec_path
        .to_str()
        .ok_or("桌面快捷方式需要有效的 UTF-8 可执行文件路径")?;
    let exe = escape_desktop_exec(raw)?;
    Ok(format!(
        "[Desktop Entry]
Type=Application
Name=Babry
Name[zh_CN]=Babry 截图
GenericName=Screenshot & Annotation Tool
GenericName[zh_CN]=截图与标注工具
Comment=Smart screenshot, annotation and desktop pinning tool
Comment[zh_CN]=智能框选截图、标注与桌面贴图工具
Exec=\"{exe}\" --gui
Icon={APP_ID}
Terminal=false
Categories=Graphics;Utility;Photography;
Keywords=screenshot;capture;annotate;ocr;pin;截图;标注;
StartupWMClass={APP_ID}
StartupNotify=true
Actions=Region;Screen;Settings;Daemon;

[Desktop Action Region]
Name=Capture Region
Name[zh_CN]=区域截图
Exec=\"{exe}\" --region

[Desktop Action Screen]
Name=Capture Screen
Name[zh_CN]=全屏截图
Exec=\"{exe}\" --screen

[Desktop Action Settings]
Name=Settings
Name[zh_CN]=偏好设置
Exec=\"{exe}\" --settings

[Desktop Action Daemon]
Name=Start Background Service
Name[zh_CN]=启动后台服务
Exec=\"{exe}\" --daemon
"
    ))
}

fn data_dir() -> Result<PathBuf, String> {
    if let Some(dir) = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return Ok(dir);
    }
    let home = env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or("无法确定 XDG_DATA_HOME 或 HOME 目录")?;
    Ok(home.join(".local/share"))
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

pub fn resolve_launcher_exe() -> Result<PathBuf, String> {
    if let Some(home) = env::var_os("HOME").filter(|v| !v.is_empty()) {
        let local_bin = PathBuf::from(home).join(".local/bin/babry");
        if is_executable(&local_bin) {
            return Ok(local_bin);
        }
    }
    let current = env::current_exe().map_err(|e| format!("无法获取当前可执行文件路径: {e}"))?;
    if current.file_name().is_some_and(|n| n == "babry-gui") {
        let sibling = current.with_file_name("babry");
        if sibling.is_file() {
            return Ok(sibling);
        }
    }
    Ok(current)
}

fn should_skip_auto_install(exe: &Path) -> bool {
    if env::var_os("BABRY_NO_DESKTOP_INSTALL").as_deref() == Some(std::ffi::OsStr::new("1")) {
        return true;
    }
    let text = exe.to_string_lossy();
    text.contains("/deps/") || text.starts_with("/tmp/")
}

fn existing_exec_target(desktop_file: &Path) -> Option<PathBuf> {
    let content = fs::read_to_string(desktop_file).ok()?;
    let line = content.lines().find(|l| l.starts_with("Exec="))?;
    let rhs = line.strip_prefix("Exec=")?.trim();
    if let Some(rest) = rhs.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    if let Some(next) = chars.next() {
                        out.push(next);
                    }
                }
                '%' => {
                    if chars.peek() == Some(&'%') {
                        chars.next();
                    }
                    out.push('%');
                }
                '"' => break,
                _ => out.push(c),
            }
        }
        (!out.is_empty()).then(|| PathBuf::from(out))
    } else {
        rhs.split_whitespace().next().map(PathBuf::from)
    }
}

// Only refresh the unmodified legacy icon. Leave user artwork and links alone.
const LEGACY_ICON: &[u8] = include_bytes!("../../tests/fixtures/babry-mark-v0.6.1.svg");

fn needs_icon(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            meta.is_file()
                && meta.len() == LEGACY_ICON.len() as u64
                && fs::read(path).is_ok_and(|bytes| bytes == LEGACY_ICON)
        }
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

fn install_into(data_dir: &Path, exec_path: &Path, force: bool) -> Result<Option<PathBuf>, String> {
    let icon_path = data_dir
        .join("icons/hicolor/scalable/apps")
        .join(format!("{APP_ID}.svg"));
    let desktop_path = data_dir
        .join("applications")
        .join(format!("{APP_ID}.desktop"));

    let mut updated = false;
    if force || needs_icon(&icon_path) {
        if let Some(parent) = icon_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("无法创建图标目录 {}: {e}", parent.display()))?;
        }
        fs::write(&icon_path, ICON_SVG)
            .map_err(|e| format!("无法写入图标 {}: {e}", icon_path.display()))?;
        updated = true;
    }

    let needs_desktop = force
        || !desktop_path.exists()
        || existing_exec_target(&desktop_path).is_some_and(|target| !target.exists());
    if needs_desktop {
        if let Some(parent) = desktop_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("无法创建桌面入口目录 {}: {e}", parent.display()))?;
        }
        let body = render_desktop_entry(exec_path)?;
        fs::write(&desktop_path, body)
            .map_err(|e| format!("无法写入桌面快捷方式 {}: {e}", desktop_path.display()))?;
        updated = true;
    }

    Ok(updated.then_some(desktop_path))
}

/// 在后台或图形工作台启动时确保 `.desktop` 快捷方式和图标已安装（测试环境自动跳过）。
pub fn ensure_installed() -> Result<Option<PathBuf>, String> {
    let current = env::current_exe().map_err(|e| e.to_string())?;
    if should_skip_auto_install(&current) {
        return Ok(None);
    }
    let data = data_dir()?;
    let exe = resolve_launcher_exe()?;
    install_into(&data, &exe, false)
}

/// 强制生成或刷新 `.desktop` 快捷方式与应用图标，并返回写入的 `.desktop` 路径。
pub fn install_force() -> Result<PathBuf, String> {
    let data = data_dir()?;
    let exe = resolve_launcher_exe()?;
    install_into(&data, &exe, true)?.ok_or_else(|| "未能生成桌面快捷方式".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_and_refreshes_desktop_entry_and_icon_idempotently() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("share");
        let bin_dir = dir.path().join("bin with space");
        fs::create_dir_all(&bin_dir).unwrap();
        let exe = bin_dir.join("babry%1");
        fs::write(&exe, b"#!/bin/sh\n").unwrap();

        let created = install_into(&data, &exe, false).unwrap().unwrap();
        assert_eq!(
            created,
            data.join("applications").join(format!("{APP_ID}.desktop"))
        );
        let icon = data
            .join("icons/hicolor/scalable/apps")
            .join(format!("{APP_ID}.svg"));
        assert_eq!(fs::read_to_string(&icon).unwrap(), ICON_SVG);
        fs::write(&icon, LEGACY_ICON).unwrap();
        assert_eq!(
            install_into(&data, &exe, false).unwrap(),
            Some(created.clone())
        );
        assert_eq!(fs::read_to_string(&icon).unwrap(), ICON_SVG);
        assert_eq!(install_into(&data, &exe, false).unwrap(), None);
        fs::write(&icon, "<svg>custom</svg>").unwrap();
        assert_eq!(install_into(&data, &exe, false).unwrap(), None);
        assert_eq!(fs::read_to_string(&icon).unwrap(), "<svg>custom</svg>");

        let content = fs::read_to_string(&created).unwrap();
        assert!(content.contains("Exec=\""));
        assert!(content.contains("babry%%1\" --gui"));
        assert!(content.contains(&format!("Icon={APP_ID}")));
        assert!(content.contains("[Desktop Action Region]"));
        assert!(content.contains("[Desktop Action Daemon]"));

        // 二次调用且目标可执行文件仍存在时应保持幂等，不重复写入。
        assert_eq!(install_into(&data, &exe, false).unwrap(), None);

        // 若原有 Exec 指向的可执行文件已被移除，自动刷新为新路径。
        fs::remove_file(&exe).unwrap();
        let new_exe = dir.path().join("babry-new");
        fs::write(&new_exe, b"#!/bin/sh\n").unwrap();
        let refreshed = install_into(&data, &new_exe, false).unwrap();
        assert_eq!(refreshed.as_deref(), Some(created.as_path()));
        let updated_content = fs::read_to_string(&created).unwrap();
        assert!(updated_content.contains("babry-new\" --gui"));
    }

    #[test]
    fn rejects_invalid_newline_in_exec_path() {
        assert!(escape_desktop_exec("/tmp/bad\npath").is_err());
        assert_eq!(
            escape_desktop_exec("/tmp/a\"b$c%d").unwrap(),
            "/tmp/a\\\"b\\$c%%d"
        );
    }
}
