//! 翻译后台常驻管理器：仅管理当前启用且需要常驻进程的翻译引擎（如 NLLB-200 或自定义后台）。
use crate::{
    config::{OcrCommand, TranslateConfig},
    ocr_worker::{Controls, State},
};
use std::{
    fs::{self, File},
    io::{self, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Worker {
    Builtin(PathBuf),
    Custom(Controls),
}

impl Worker {
    pub fn configured(config: &TranslateConfig) -> Option<Self> {
        if let Some(c) = &config.controls {
            return Some(Self::Custom(c.clone()));
        }
        let OcrCommand::Args(args) = config.command.as_ref()? else {
            return None;
        };
        let [cmd] = args.as_slice() else {
            return None;
        };
        let root = PathBuf::from(std::env::var_os("HOME")?).join(".config/babry/translate");
        let dir = Path::new(cmd).parent()?;
        let id = dir.file_name()?.to_str()?;
        (dir.parent() == Some(&root)
            && dir.join("run.py") == Path::new(cmd)
            && matches!(id, "nllb-200" | "ollama" | "bing" | "google")
            && dir.symlink_metadata().ok()?.is_dir()
            && fs::read_to_string(dir.join(".babry-translate")).ok()? == id)
            .then(|| Self::Builtin(dir.into()))
    }

    /// 只有本地重模型（NLLB-200）或自定义控制命令需要常驻后台进程。
    pub fn supports_daemon(&self) -> bool {
        match self {
            Self::Custom(_) => true,
            Self::Builtin(dir) => dir.file_name().and_then(|s| s.to_str()) == Some("nllb-200"),
        }
    }

    pub fn enabled(config: &TranslateConfig) -> Option<Self> {
        if config.is_available() {
            Self::configured(config).filter(Self::supports_daemon)
        } else {
            None
        }
    }

    fn for_startup(config: &TranslateConfig) -> Option<Self> {
        if config.autostart {
            Self::enabled(config)
        } else {
            None
        }
    }

    pub(crate) fn use_background(config: &TranslateConfig) -> bool {
        match Self::configured(config) {
            Some(Self::Builtin(dir)) => busy(&dir).unwrap_or(false),
            _ => config.autostart,
        }
    }

    pub fn state(&self) -> io::Result<State> {
        if !self.supports_daemon() {
            return Ok(State::Stopped);
        }
        match self {
            Self::Custom(c) => {
                // 通过 Controls 复用状态检查；自定义启动命令交由 set/stop_managed 处理。
                let status = c
                    .status
                    .as_deref()
                    .ok_or_else(|| io::Error::other("请配置 status_command 以查询翻译后台状态"))?;
                let out = Command::new("timeout")
                    .args(["-k", "1", "2", "sh", "-c", status])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()?;
                match out.code() {
                    Some(0) => Ok(State::Running),
                    Some(1 | 3) => Ok(State::Stopped),
                    Some(code) => Err(io::Error::other(format!("状态查询失败（退出码 {code}）"))),
                    None => Err(io::Error::other("状态查询被中断")),
                }
            }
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

    pub fn stop_managed(&self) -> io::Result<()> {
        match self {
            Self::Custom(c) => {
                let _ = c;
                Ok(())
            }
            Self::Builtin(dir) => stop_builtin(dir),
        }
    }

    pub fn set(&self, start: bool) -> io::Result<()> {
        if !self.supports_daemon() {
            return Ok(());
        }
        match self {
            Self::Custom(c) => {
                let script = if start { &c.start } else { &c.kill };
                let status = Command::new("timeout")
                    .args(["-k", "1", "8", "sh", "-c", script])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()?;
                if status.success() {
                    Ok(())
                } else {
                    Err(io::Error::other(format!("翻译控制命令失败 ({status})")))
                }
            }
            Self::Builtin(dir) if !start => stop_builtin(dir),
            Self::Builtin(dir) => {
                let _guard = locked(&dir.join("control.lock"))?;
                if busy(dir)? {
                    return Ok(());
                }
                let _ = fs::remove_file(dir.join("worker.error"));
                let ok = Command::new(dir.join("run.py"))
                    .arg("--start")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()?
                    .success();
                if !ok {
                    return Err(io::Error::other("无法启动翻译服务，请检查 Python 和已安装引擎"));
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
        .map_err(|_| io::Error::other("翻译后台正在切换，请稍后重试"))?;
    Ok(Lock(lock))
}

fn wait_for(mut check: impl FnMut() -> io::Result<bool>) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if check()? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::Error::other("翻译后台状态未按预期切换"));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

pub fn stop_builtin(dir: &Path) -> io::Result<()> {
    let _guard = locked(&dir.join("control.lock"))?;
    if !busy(dir)? {
        return Ok(());
    }
    let mut conn = UnixStream::connect(dir.join("worker.sock"))?;
    conn.set_write_timeout(Some(Duration::from_secs(1)))?;
    conn.write_all(b"stop")?;
    wait_for(|| Ok(!busy(dir)?))
}

pub fn launch(config: &TranslateConfig) {
    if std::env::var_os("BABRY_PANEL_HANDOFF").is_none()
        && let Some(worker) = Worker::for_startup(config)
    {
        thread::spawn(move || {
            if matches!(
                crate::daemon::send(&crate::daemon::Request::Status),
                Ok(None)
            ) && let Err(e) = worker.set(true)
            {
                eprintln!("Babry 翻译: {e}");
            }
        });
    }
}

pub fn launch_daemon(config: &TranslateConfig) -> Option<thread::JoinHandle<()>> {
    Worker::for_startup(config).map(|worker| {
        thread::spawn(move || {
            if let Err(e) = worker.set(true) {
                eprintln!("Babry 翻译: {e}");
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_socket_and_markers_report_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nllb-200");
        fs::create_dir_all(&path).unwrap();
        let worker = Worker::Builtin(path.clone());
        let _sock = std::os::unix::net::UnixListener::bind(path.join("worker.sock")).unwrap();
        let guard = locked(&path.join("worker.lock")).unwrap();
        assert_eq!(worker.state().unwrap(), State::Warming);
        File::create(path.join("worker.ready")).unwrap();
        assert_eq!(worker.state().unwrap(), State::Running);
        drop(guard);
        assert_eq!(worker.state().unwrap(), State::Stopped);
    }
}
