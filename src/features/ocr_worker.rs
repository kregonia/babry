//! Manage only the active, enabled OCR profile. The state comes from the
//! worker's kernel lock, a live child identity, or an explicit status command.
use crate::config::{OcrCommand, OcrConfig};
use std::{
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Controls {
    pub start: String,
    pub kill: String,
    pub status: Option<String>,
}
impl Controls {
    pub fn parse(
        start: Option<&str>,
        kill: Option<&str>,
        status: Option<&str>,
    ) -> Result<Option<Self>, String> {
        match (start, kill, status) {
            (None, None, None) => Ok(None),
            (Some(a), Some(b), c)
                if !a.trim().is_empty()
                    && !b.trim().is_empty()
                    && c.is_none_or(|s| !s.trim().is_empty()) =>
            {
                Ok(Some(Self {
                    start: a.into(),
                    kill: b.into(),
                    status: c.map(str::to_owned),
                }))
            }
            _ => Err(
                "自定义 OCR 后台需要同时填写 start_command 和 kill_command，命令不能为空".into(),
            ),
        }
    }

    fn state_file(&self) -> io::Result<PathBuf> {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .or_else(|| std::env::var_os("HOME"))
            .ok_or_else(|| io::Error::other("没有 OCR 运行目录"))?;
        let runtime = PathBuf::from(base).join(".babry-workers");
        crate::daemon::private_directory(&runtime).map_err(io::Error::other)?;
        let mut hash = DefaultHasher::new();
        self.hash(&mut hash);
        Ok(runtime.join(format!("{:016x}", hash.finish())))
    }

    fn tracked_pid(&self) -> io::Result<Option<u32>> {
        let info = match fs::read_to_string(self.state_file()?) {
            Ok(s) => s,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let Some((pid, stamp)) = info.split_once(' ') else {
            return Ok(None);
        };
        let Ok(pid) = pid.parse::<u32>() else {
            return Ok(None);
        };
        Ok((process_stamp(pid).as_deref() == Some(stamp)).then_some(pid))
    }

    fn running(&self) -> io::Result<bool> {
        if let Some(probe) = &self.status {
            return match shell(probe, None, 2)? {
                0 => Ok(true),
                1 | 3 => Ok(false),
                code => Err(io::Error::other(format!("状态查询失败（退出码 {code}）"))),
            };
        }
        Ok(self.tracked_pid()?.is_some())
    }

    fn change(&self, start: bool, managed_only: bool) -> io::Result<()> {
        let path = self.state_file()?;
        let _guard = locked(&path.with_extension("lock"))?;
        // 自动清理只处理 Babry 启动的服务，不停止用户自行运行的自定义引擎。
        if managed_only && !path.is_file() {
            return Ok(());
        }
        if self.running()? == start {
            if !start {
                let _ = fs::remove_file(path);
            }
            return Ok(());
        }
        if start && self.status.is_none() {
            // Without a separate status probe start_command must stay in the foreground.
            let mut child = quiet(Command::new("sh").args(["-c", &self.start]))
                .process_group(0)
                .spawn()?;
            let pid = child.id();
            let stamp = process_stamp(pid);
            thread::spawn(move || {
                let _ = child.wait();
            });
            if let Some(stamp) = stamp {
                fs::write(&path, format!("{pid} {stamp}"))?;
            }
            thread::sleep(Duration::from_millis(120));
            if !self.running()? {
                return Err(io::Error::other(
                    "启动命令已退出。后台服务请配置 status_command",
                ));
            }
            return Ok(());
        }
        let pid = if self.status.is_none() {
            self.tracked_pid()?
        } else {
            None
        };
        let code = shell(if start { &self.start } else { &self.kill }, pid, 8)?;
        if code != 0 {
            return Err(io::Error::other(format!(
                "OCR 控制命令失败（退出码 {code}）"
            )));
        }
        wait_for(|| Ok(self.running()? == start))?;
        if start {
            // status_command 可能管理独立的服务，无法用子进程 PID 记录归属。
            fs::write(path, "managed")?;
        } else {
            let _ = fs::remove_file(path);
        }
        Ok(())
    }
}

// /proc stat field 22 distinguishes a reused PID. Ignore zombies.
fn process_stamp(pid: u32) -> Option<String> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = stat.rsplit_once(") ")?.1.split_whitespace();
    if matches!(fields.next()?, "Z" | "X") {
        return None;
    }
    fields.nth(18).map(str::to_owned)
}

fn quiet(cmd: &mut Command) -> &mut Command {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
}
fn shell(script: &str, pid: Option<u32>, timeout: u32) -> io::Result<i32> {
    let mut cmd = Command::new("timeout");
    cmd.args(["-k", "1", &timeout.to_string(), "sh", "-c", script])
        .env_remove("BABRY_OCR_PID");
    if let Some(pid) = pid {
        cmd.env("BABRY_OCR_PID", pid.to_string());
    }
    quiet(&mut cmd)
        .status()?
        .code()
        .ok_or_else(|| io::Error::other("控制命令被中断"))
}
fn wait_for(mut check: impl FnMut() -> io::Result<bool>) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if check()? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("OCR 后台状态未按预期切换"));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Worker {
    Builtin(PathBuf),
    Custom(Controls),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Stopped,
    Warming,
    Running,
}

impl Worker {
    pub fn configured(config: &OcrConfig) -> Option<Self> {
        if let Some(c) = &config.controls {
            return Some(Self::Custom(c.clone()));
        }
        let OcrCommand::Args(args) = config.command.as_ref()? else {
            return None;
        };
        let [cmd, arg] = args.as_slice() else {
            return None;
        };
        let root = PathBuf::from(std::env::var_os("HOME")?).join(".config/babry/ocr");
        let dir = Path::new(cmd).parent()?;
        let id = dir.file_name()?.to_str()?;
        (arg == "{image}"
            && dir.parent() == Some(&root)
            && dir.join("run.py") == Path::new(cmd)
            && matches!(id, "paddle-ocr-1.8" | "pp-ocrv5-mobile" | "tesseract")
            && dir.symlink_metadata().ok()?.is_dir()
            && fs::read_to_string(dir.join(".babry-ocr")).ok()? == id)
            .then(|| Self::Builtin(dir.into()))
    }
    pub fn enabled(config: &OcrConfig) -> Option<Self> {
        if config.is_available() {
            Self::configured(config)
        } else {
            None
        }
    }
    fn for_startup(config: &OcrConfig) -> Option<Self> {
        if config.autostart {
            Self::enabled(config)
        } else {
            None
        }
    }

    /// 按次识别也要复用手动启动的内置引擎。停止后仅执行本次识别，
    /// 不让适配器按持久化的自启动偏好重新拉起常驻进程。
    pub(crate) fn use_background(config: &OcrConfig) -> bool {
        match Self::configured(config) {
            Some(Self::Builtin(dir)) => busy(&dir).unwrap_or(false),
            _ => config.autostart,
        }
    }

    pub fn stop_managed(&self) -> io::Result<()> {
        match self {
            Self::Custom(c) => c.change(false, true),
            Self::Builtin(dir) => stop_builtin(dir),
        }
    }
    pub fn state(&self) -> io::Result<State> {
        match self {
            Self::Custom(c) => Ok(if c.running()? {
                State::Running
            } else {
                State::Stopped
            }),
            Self::Builtin(dir) => {
                if !busy(dir)? {
                    return Ok(State::Stopped);
                }
                if dir.join("worker.ready").exists() {
                    Ok(State::Running)
                } else {
                    Ok(State::Warming)
                }
            }
        }
    }

    pub fn set(&self, start: bool) -> io::Result<()> {
        match self {
            Self::Custom(c) => c.change(start, false),
            Self::Builtin(dir) if !start => stop_builtin(dir),
            Self::Builtin(dir) => {
                let _guard = locked(&dir.join("control.lock"))?;
                upgrade(dir)?;
                if busy(dir)? {
                    return Ok(());
                }
                let _ = fs::remove_file(dir.join("worker.error"));
                if !quiet(Command::new(dir.join("run.py")).arg("--start"))
                    .status()?
                    .success()
                {
                    return Err(io::Error::other(
                        "无法启动 OCR，请检查 Python 和已安装的引擎",
                    ));
                }
                wait_for(|| {
                    if let Ok(err) = fs::read_to_string(dir.join("worker.error")) {
                        return Err(io::Error::other(err));
                    }
                    Ok(busy(dir)? && dir.join("worker.sock").exists())
                })
            }
        }
    }
}

fn busy(dir: &Path) -> io::Result<bool> {
    let lock = match File::open(dir.join("worker.lock")) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    match lock.try_lock_shared() {
        Ok(()) => {
            lock.unlock()?;
            Ok(false)
        }
        Err(fs::TryLockError::WouldBlock) => Ok(true),
        Err(fs::TryLockError::Error(e)) => Err(e),
    }
}

struct Lock(File);
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
fn locked(path: &Path) -> io::Result<Lock> {
    let lock = File::options().create(true).append(true).open(path)?;
    lock.try_lock()
        .map_err(|_| io::Error::other("OCR 后台正在切换，请稍后重试"))?;
    Ok(Lock(lock))
}

pub fn stop_builtin(dir: &Path) -> io::Result<()> {
    let _guard = locked(&dir.join("control.lock"))?;
    stop_locked(dir)
}
fn stop_locked(dir: &Path) -> io::Result<()> {
    if !busy(dir)? {
        return Ok(());
    }
    let mut conn = UnixStream::connect(dir.join("worker.sock"))?;
    conn.set_write_timeout(Some(Duration::from_secs(1)))?;
    conn.write_all(b"stop")?;
    wait_for(|| Ok(!busy(dir)?))
}

// Only replace the exact adapter shipped in 0.6.1. Never overwrite user edits.
fn upgrade(dir: &Path) -> io::Result<()> {
    const SCRIPT: &[u8] = include_bytes!("../../ui/console/ocr/run.py");
    let path = dir.join("run.py");
    if fs::read(&path)? == SCRIPT {
        return Ok(());
    }
    let digest = Command::new("sha256sum").arg(&path).output()?;
    if !digest.status.success()
        || !digest
            .stdout
            .starts_with(b"e46235b69d36877e4ec72776a48f4da1bce511e37c44ba55c14958058f752a88 ")
    {
        return Err(io::Error::other(
            "OCR 脚本已修改或版本不兼容，请通过设备页重新安装",
        ));
    }
    stop_locked(dir)?;
    let mut script = tempfile::NamedTempFile::new_in(dir)?;
    script.write_all(SCRIPT)?;
    script
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o700))?;
    script.persist(path)?;
    Ok(())
}

/// 同一常驻会话只在启动时预热一次。手动停止后，打开设置、由工作台
/// 进入截图或由后台接收下一次截图请求，都不应擅自重启 OCR。
pub fn launch(config: &OcrConfig) {
    if std::env::var_os("BABRY_PANEL_HANDOFF").is_none()
        && let Some(worker) = Worker::for_startup(config)
    {
        thread::spawn(move || {
            if matches!(
                crate::daemon::send(&crate::daemon::Request::Status),
                Ok(None)
            ) {
                start(worker);
            }
        });
    }
}

pub fn launch_daemon(config: &OcrConfig) -> Option<thread::JoinHandle<()>> {
    Worker::for_startup(config).map(|worker| thread::spawn(move || start(worker)))
}

fn start(worker: Worker) {
    if let Err(e) = worker.set(true) {
        eprintln!("Babry OCR: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_needs_complete_controls_and_an_enabled_engine() {
        assert!(Controls::parse(Some("start"), None, None).is_err());
        assert!(Controls::parse(None, Some("stop"), None).is_err());
        assert!(Controls::parse(None, None, None).unwrap().is_none());
        let mut cfg = OcrConfig {
            command: Some(OcrCommand::Shell("recognize".into())),
            controls: Controls::parse(Some("start"), Some("stop"), None).unwrap(),
            ..Default::default()
        };
        assert!(Worker::for_startup(&cfg).is_some());
        cfg.enabled = Some(false);
        assert!(Worker::for_startup(&cfg).is_none());
        assert!(Worker::enabled(&cfg).is_none());
        cfg.enabled = Some(true);
        cfg.autostart = false;
        assert!(Worker::for_startup(&cfg).is_none());
        assert!(Worker::enabled(&cfg).is_some());
        assert!(launch_daemon(&cfg).is_none());
    }

    #[test]
    fn stale_socket_and_markers_do_not_report_a_worker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let worker = Worker::Builtin(path.into());
        let _socket = std::os::unix::net::UnixListener::bind(path.join("worker.sock")).unwrap();
        let guard = locked(&path.join("worker.lock")).unwrap();
        assert_eq!(worker.state().unwrap(), State::Warming);
        File::create(path.join("worker.ready")).unwrap();
        assert_eq!(worker.state().unwrap(), State::Running);
        drop(guard);
        assert_eq!(worker.state().unwrap(), State::Stopped);
    }

    #[test]
    fn failed_probe_is_distinct_from_stopped() {
        for (probe, expected) in [
            ("exit 0", Some(true)),
            ("exit 3", Some(false)),
            ("exit 127", None),
        ] {
            let controls = Controls::parse(Some("launch"), Some("stop"), Some(probe))
                .unwrap()
                .unwrap();
            assert_eq!(controls.running().ok(), expected);
        }
        assert!(process_stamp(std::process::id()).is_some());
    }
}
