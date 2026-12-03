//! 安装后的预览入口：systemd 用户 slice 对所有 Babry 后代做**合计**记账。
//! 不在现有 shell/桌面的 cgroup 上设置限额。开发用的原始二进制也可不依赖 systemd。
use babry::cli;
use std::{
    env,
    ffi::OsStr,
    fs,
    os::unix::process::CommandExt,
    path::{Component, Path},
    process::Command,
};

const TOTAL: &str = "babrypreview.slice";
const BACKGROUND: &str = "babrypreview-background.slice";
const LIMITS: &str = "BABRY_PREVIEW_LIMITS";
const ENTERING: &str = "BABRY_PREVIEW_ENTERING_SLICE";

fn cap(path: &Path, limit: u64) -> Result<(), String> {
    let file = path.join("memory.max");
    let actual =
        fs::read_to_string(&file).map_err(|e| format!("无法读取 {}: {e}", file.display()))?;
    if actual
        .trim()
        .parse::<u64>()
        .is_ok_and(|n| n > 0 && n <= limit)
    {
        return Ok(());
    }
    Err(format!(
        "内存限额未生效（{} = {}），请运行 gui/install-preview.sh 安装预览版单元",
        file.display(),
        actual.trim()
    ))
}

/// 根据实在的 cgroup 路径判断，不能把「已调用 systemd-run」误当作限额生效。
fn in_slice(path: &Path, mount: &Path, background: bool) -> Result<bool, String> {
    let mut here = mount.to_owned();
    let (mut total, mut bg) = (false, false);
    for part in path.components() {
        let Component::Normal(name) = part else {
            continue;
        };
        here.push(name);
        if name == TOTAL {
            cap(&here, 160_000_000)?;
            total = true;
        }
        if total && name == BACKGROUND {
            cap(&here, 80_000_000)?;
            bg = true;
        }
    }
    Ok(total && bg == background)
}

pub fn enter(command: &cli::Command) -> Result<(), String> {
    let invoked = env::args_os().next();
    if !invoked
        .as_deref()
        .is_some_and(|arg| Path::new(arg).file_name() == Some(OsStr::new("babry-preview")))
        && env::var_os(LIMITS).as_deref() != Some(OsStr::new("1"))
    {
        return Ok(());
    }
    let background = matches!(
        command,
        cli::Command::Daemon | cli::Command::Gui | cli::Command::Settings
    );
    let text = fs::read_to_string("/proc/self/cgroup").map_err(|e| e.to_string())?;
    let path = text
        .lines()
        .find_map(|l| l.strip_prefix("0::"))
        .ok_or("预览版严格内存模式需要 cgroup v2")?;
    let scope = if background { BACKGROUND } else { TOTAL };
    if in_slice(Path::new(path), Path::new("/sys/fs/cgroup"), background)?
        && env::var_os(LIMITS).as_deref() == Some(OsStr::new("1"))
    {
        return Ok(());
    }
    if env::var_os(ENTERING).as_deref() == Some(OsStr::new(scope)) {
        return Err(format!(
            "未进入预览版内存控制组 {scope}；不在无限额模式下继续"
        ));
    }
    // --scope 保留调用方的显示连接、XDG 配置和工作目录，不从用户服务管理器猜测。
    let program = env::current_exe().map_err(|e| e.to_string())?;
    // 从设置窗口 exec 到截图会沿用同一 PID。systemd 的默认 scope 名在这时会冲突。
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let unit = format!(
        "--unit=babry-preview-{}-{nonce:x}.scope",
        std::process::id()
    );
    let error = Command::new("systemd-run")
        .arg(unit)
        .args([
            "--user",
            "--scope",
            "--quiet",
            "--collect",
            "--expand-environment=no",
            "--slice",
            scope,
            "--",
        ])
        .arg(program)
        .args(env::args_os().skip(1))
        .env(LIMITS, "1")
        .env(ENTERING, scope)
        .exec();
    Err(format!("无法启动有限额的 Babry 会话: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cap_checks_real_slice_ancestors_including_children_and_fails_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join(TOTAL);
        fs::create_dir_all(root.join(BACKGROUND)).unwrap();
        fs::write(root.join("memory.max"), "159997952").unwrap();
        fs::write(root.join(BACKGROUND).join("memory.max"), "79998976").unwrap();
        let cap_scope = Path::new("/babrypreview.slice/capture.scope");
        let bg_scope = Path::new("/babrypreview.slice/babrypreview-background.slice/window.scope");
        assert!(in_slice(cap_scope, tmp.path(), false).unwrap());
        assert!(!in_slice(cap_scope, tmp.path(), true).unwrap());
        assert!(in_slice(bg_scope, tmp.path(), true).unwrap());
        assert!(!in_slice(bg_scope, tmp.path(), false).unwrap());
        assert!(!in_slice(Path::new("/whatever.slice/user.scope"), tmp.path(), true).unwrap());
        fs::write(root.join("memory.max"), "max").unwrap();
        assert!(in_slice(bg_scope, tmp.path(), true).is_err());
    }
}
