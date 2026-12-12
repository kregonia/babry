//! Only fixed identifiers ever become paths. Custom commands are never managed files.
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::fs::DirBuilderExt,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Paddle,
    Mobile,
    Tesseract,
}
pub const ENGINES: [Engine; 3] = [Engine::Paddle, Engine::Mobile, Engine::Tesseract];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Device {
    #[default]
    Auto,
    Cuda,
    Rocm,
    Xpu,
    Cpu,
}
impl Device {
    pub const ALL: [Self; 5] = [Self::Auto, Self::Cuda, Self::Rocm, Self::Xpu, Self::Cpu];
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Cuda => "CUDA",
            Self::Rocm => "ROCm",
            Self::Xpu => "XPU",
            Self::Cpu => "CPU",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Auto => "自动选择（推荐）",
            Self::Cuda => "NVIDIA CUDA",
            Self::Rocm => "AMD ROCm",
            Self::Xpu => "Intel XPU",
            Self::Cpu => "CPU",
        }
    }
    pub fn probe(self, engine: Engine) -> String {
        match Command::new("python3")
            .args([
                "-I",
                "-c",
                include_str!("../ocr/devices.py"),
                engine.id(),
                self.key(),
            ])
            .output()
        {
            Ok(out) if out.status.success() => {
                String::from_utf8_lossy(&out.stdout).trim().to_string()
            }
            _ => "检测失败，请检查 Python 3 环境".to_owned(),
        }
    }
}

impl Engine {
    pub fn id(self) -> &'static str {
        match self {
            Self::Paddle => "paddle-ocr-1.8",
            Self::Mobile => "pp-ocrv5-mobile",
            Self::Tesseract => "tesseract",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Paddle => self.id(),
            Self::Mobile => "PP-OCRv5 Mobile",
            Self::Tesseract => "Tesseract",
        }
    }
    fn info(self, key: &str) -> Option<String> {
        fs::read_to_string(root().ok()?.join(self.id()).join(key)).ok()
    }
    pub fn requested(self) -> Device {
        let stored = self.info("requested");
        Device::ALL
            .into_iter()
            .find(|d| Some(d.key()) == stored.as_deref())
            .unwrap_or_default()
    }
    pub fn runtime(self) -> String {
        let name = self.info("runtime").unwrap_or_else(|| "CPU".into());
        if name == "CPU"
            && (self.info("backend").is_some_and(|v| v != "CPU")
                || !matches!(self.requested(), Device::Auto | Device::Cpu))
        {
            "CPU（已回退）".into()
        } else {
            name
        }
    }
    pub fn reason(self) -> String {
        if self.info("backend").is_some_and(|v| v != "CPU")
            && self.info("runtime").as_deref() == Some("CPU")
        {
            return "加速运行失败，已切换 CPU".into();
        }
        self.info("warning")
            .or_else(|| self.info("reason"))
            .unwrap_or_default()
    }
    pub fn worker(self) -> bool {
        self != Self::Tesseract
    }

    pub fn installed(self) -> bool {
        root().is_ok_and(|dir| {
            managed(&dir.join(self.id()), self) && dir.join(self.id()).join("run.py").is_file()
        })
    }
}

fn root() -> io::Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join(".config/babry/ocr"))
        .ok_or_else(|| io::Error::other("没有有效的 HOME 路径"))
}

fn managed(path: &Path, engine: Engine) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
        && fs::read_to_string(path.join(".babry-ocr")).is_ok_and(|id| id == engine.id())
}

struct DirectoryLock(File);

impl Drop for DirectoryLock {
    fn drop(&mut self) {
        // A concurrent fork can keep a duplicate descriptor alive until exec.
        // Release the lock when this operation ends, even if a copy still exists.
        let _ = self.0.unlock();
    }
}

fn exclusive(path: &Path) -> io::Result<DirectoryLock> {
    let file = File::open(path)?;
    file.try_lock()
        .map_err(|_| io::Error::other("引擎正在安装或识别，请稍后再试"))?;
    Ok(DirectoryLock(file))
}

pub struct Progress {
    pub done: u64,
    pub total: u64,
    pub label: String,
}
impl Progress {
    fn parse(line: &str) -> Option<Self> {
        let mut parts = line.splitn(3, ' ');
        Some(Self {
            done: parts.next()?.parse().ok()?,
            total: parts.next()?.parse().ok()?,
            label: parts.next()?.into(),
        })
    }
}

pub fn install(engine: Engine, device: Device, progress: impl FnMut(Progress)) -> io::Result<()> {
    install_at(&root()?, engine, device, progress)
}

fn install_at(
    root: &Path,
    engine: Engine,
    device: Device,
    mut progress: impl FnMut(Progress),
) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)?;
    let _guard = exclusive(root)?;
    let dest = root.join(engine.id());
    let replace = managed(&dest, engine);
    if !replace && dest.symlink_metadata().is_ok() {
        return Err(io::Error::other("安装目录已存在，未覆盖原文件"));
    }
    let work = tempfile::Builder::new()
        .prefix(".install-")
        .tempdir_in(root)?;
    let dir = work.path();
    for (name, data) in [
        ("install.py", include_str!("../ocr/install.py")),
        ("run.py", include_str!("../ocr/run.py")),
        ("assets.json", include_str!("../ocr/assets.json")),
        ("devices.py", include_str!("../ocr/devices.py")),
        ("mobile.py", include_str!("../ocr/mobile.py")),
    ] {
        fs::write(dir.join(name), data)?;
    }
    let log = dir.join("install.log");
    let mut cmd = if std::env::var("BABRY_MEMORY_LIMITS").as_deref() == Ok("1") {
        let mut c = Command::new("systemd-run");
        c.args(["--user", "--scope", "--quiet", "--collect", "python3"]);
        c
    } else {
        Command::new("python3")
    };
    let mut child = cmd
        .args(["-I", "-u"])
        .arg(dir.join("install.py"))
        .arg(engine.id())
        .arg(device.key())
        .env_remove("BABRY_MEMORY_LIMITS")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(File::create(&log)?)
        .spawn()
        .map_err(|e| {
            io::Error::other(format!("无法启动安装器，请检查 Python 3 和 systemd：{e}"))
        })?;
    for line in BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map_while(Result::ok)
    {
        if let Some(step) = Progress::parse(&line) {
            progress(step);
        }
    }
    if !child.wait()?.success() {
        let log = fs::read_to_string(log)?;
        let error = log
            .lines()
            .rev()
            .find(|s| !s.is_empty() && !s.starts_with("安装步骤失败"))
            .unwrap_or("安装失败");
        return Err(io::Error::other(
            error.chars().take(140).collect::<String>(),
        ));
    }
    if replace && dir.join("requested").is_file() && managed(&dest, engine) {
        for file in ["requested", "reason"] {
            fs::rename(dir.join(file), dest.join(file))?;
        }
        return Ok(());
    }
    let ready = dir.join("engine");
    fs::write(ready.join(".babry-ocr"), engine.id())?;
    // Keep the running installation intact until the replacement has passed its self-test.
    let previous = dir.join("previous");
    let _old = if replace {
        if !managed(&dest, engine) {
            return Err(io::Error::other("安装目录已更改，请重试"));
        }
        if engine.worker() {
            stop_worker(&dest)?;
        }
        let lock = exclusive(&dest)?;
        fs::rename(&dest, &previous)?;
        Some(lock)
    } else {
        None
    };
    if let Err(e) = fs::rename(ready, &dest) {
        if replace && fs::rename(&previous, &dest).is_err() {
            return Err(io::Error::other(format!(
                "切换失败，原引擎保留在 {}/previous",
                work.keep().display()
            )));
        }
        return Err(e);
    }
    if engine.worker() {
        progress(Progress {
            done: 1,
            total: 1,
            label: "预热 Paddle 模型，首次启动约需半分钟".into(),
        });
        warm_at(&dest, engine).map_err(|e| io::Error::other(format!("已安装，但预热失败：{e}")))?;
    }
    Ok(())
}

pub fn warm(engine: Engine) -> io::Result<()> {
    warm_at(&root()?.join(engine.id()), engine)
}

fn warm_at(dir: &Path, engine: Engine) -> io::Result<()> {
    if !managed(dir, engine) {
        return Err(io::Error::other("请先安装 Paddle"));
    }
    let output = Command::new(dir.join("run.py")).arg("--warm").output()?;
    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr)
                .chars()
                .take(120)
                .collect::<String>(),
        ));
    }
    Ok(())
}

fn stop_worker(dir: &Path) -> io::Result<()> {
    let Ok(mut socket) = UnixStream::connect(dir.join("worker.sock")) else {
        return Ok(());
    };
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    socket.write_all(b"stop")?;
    socket.shutdown(std::net::Shutdown::Write)?;
    socket.read_to_end(&mut Vec::new())?;
    // The socket closes before Python has released the shared directory lock.
    for _ in 0..100 {
        if exclusive(dir).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(io::Error::other("Paddle 正在退出，请稍后重试"))
}

// Hold both directory locks across the config update. An in-use installation
// must not be disabled just because an uninstall was attempted.
pub struct Removal {
    _root: DirectoryLock,
    _engine: DirectoryLock,
    path: PathBuf,
    trash: tempfile::TempDir,
}

impl Removal {
    pub fn prepare(engine: Engine) -> io::Result<Self> {
        Self::at(&root()?, engine)
    }

    fn at(root: &Path, engine: Engine) -> io::Result<Self> {
        let guard = exclusive(root)?;
        let path = root.join(engine.id());
        if !managed(&path, engine) {
            return Err(io::Error::other("不是 Babry 安装的引擎，未删除任何文件"));
        }
        if engine.worker() {
            stop_worker(&path)?;
        }
        let using = exclusive(&path)?;
        let trash = tempfile::Builder::new()
            .prefix(".remove-")
            .tempdir_in(root)?;
        Ok(Self {
            _root: guard,
            _engine: using,
            path,
            trash,
        })
    }

    pub fn finish(self) -> io::Result<()> {
        fs::rename(self.path, self.trash.path().join("engine"))?;
        self.trash.close()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn same_backend_only_updates_preference() {
        let root = tempfile::tempdir().unwrap();
        let engine = Engine::Tesseract;
        let dest = root.path().join(engine.id());
        fs::create_dir_all(dest.join("lib")).unwrap();
        fs::create_dir_all(dest.join("model")).unwrap();
        let python = Command::new("python3")
            .args([
                "-I",
                "-c",
                "import sys;print('cp%d%d'%sys.version_info[:2],end='')",
            ])
            .output()
            .unwrap();
        fs::write(dest.join("abi"), python.stdout).unwrap();
        for (name, value) in [
            (".babry-ocr", engine.id()),
            ("run.py", include_str!("../ocr/run.py")),
            ("backend", "CPU"),
            ("runtime", "CPU"),
            ("requested", "auto"),
            ("keep", "unchanged"),
        ] {
            fs::write(dest.join(name), value).unwrap();
        }
        install_at(root.path(), engine, Device::Xpu, |_| {
            panic!("unexpected download")
        })
        .unwrap();
        assert_eq!(fs::read_to_string(dest.join("requested")).unwrap(), "XPU");
        assert_eq!(fs::read_to_string(dest.join("runtime")).unwrap(), "CPU");
        assert_eq!(fs::read_to_string(dest.join("keep")).unwrap(), "unchanged");
        assert!(
            fs::read_to_string(dest.join("reason"))
                .unwrap()
                .contains("CPU")
        );
    }

    #[test]
    fn directory_lock_is_released_even_with_an_inherited_descriptor() {
        let root = tempfile::tempdir().unwrap();
        let lock = exclusive(root.path()).unwrap();
        let _inherited = lock.0.try_clone().unwrap();
        assert!(exclusive(root.path()).is_err());
        drop(lock);
        assert!(exclusive(root.path()).is_ok());
    }

    #[test]
    fn delete_only_our_install_and_cache() {
        let root = tempfile::tempdir().unwrap();
        let engine = Engine::Tesseract;
        let path = root.path().join(engine.id());
        let external = tempfile::tempdir().unwrap();
        let keep = external.path().join("keep");
        fs::write(&keep, b"user file").unwrap();
        symlink(external.path(), &path).unwrap();
        assert!(
            Removal::at(root.path(), engine)
                .and_then(Removal::finish)
                .is_err()
        );
        fs::remove_file(&path).unwrap();
        fs::create_dir_all(path.join("cache/hf")).unwrap();
        assert!(
            Removal::at(root.path(), engine)
                .and_then(Removal::finish)
                .is_err()
        );
        fs::write(path.join(".babry-ocr"), engine.id()).unwrap();
        fs::write(path.join("cache/hf/data"), b"cached").unwrap();
        symlink(external.path(), path.join("lib")).unwrap();
        let file = File::open(&path).unwrap();
        file.lock_shared().unwrap();
        assert!(
            Removal::at(root.path(), engine)
                .and_then(Removal::finish)
                .is_err()
        );
        file.unlock().unwrap();
        Removal::at(root.path(), engine)
            .and_then(Removal::finish)
            .unwrap();
        assert!(keep.exists() && !path.exists());
    }

    #[test]
    #[ignore = "Downloads all built-in engines. Set BABRY_OCR_TEST_IMAGE to a 460x100 Babry OCR 123 PNG."]
    fn online_engines() {
        use babry::{
            config::{OcrCommand, OcrConfig, OcrFormat},
            ocr,
        };
        let image = fs::read(std::env::var_os("BABRY_OCR_TEST_IMAGE").unwrap()).unwrap();
        let root = tempfile::tempdir().unwrap();
        for engine in ENGINES {
            let mut progress = false;
            install_at(root.path(), engine, Device::Auto, |step| {
                if step.total > 1000 && step.done > 0 && step.done < step.total {
                    progress = true;
                }
                eprintln!("{} {} {}", step.done, step.total, step.label);
            })
            .unwrap();
            assert!(progress);
            let script = root.path().join(engine.id()).join("run.py");
            let config = OcrConfig {
                command: Some(OcrCommand::Args(vec![
                    script.to_string_lossy().into_owned(),
                    "{image}".into(),
                ])),
                format: OcrFormat::Json,
                ..Default::default()
            };
            for _ in 0..3 {
                let start = std::time::Instant::now();
                let result = ocr::run(image.clone(), 460, 100, &config).unwrap();
                eprintln!("{engine:?} {:?}: {}", start.elapsed(), result.text);
                assert_eq!(result.text.trim(), "Babry OCR 123");
                if engine != Engine::Paddle {
                    assert!(!result.blocks.is_empty());
                }
            }
            Removal::at(root.path(), engine)
                .and_then(Removal::finish)
                .unwrap();
            assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        }
    }
}
