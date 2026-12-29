//! 管理内置翻译适配器安装与卸载（`~/.config/babry/translate/<id>/`）。
use babry::config::OcrMirrors;
use std::{
    fs,
    io::{self, BufRead, BufReader},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslateEngine {
    Nllb,
    Ollama,
    Bing,
    Google,
}

pub const TRANSLATE_ENGINES: [TranslateEngine; 4] = [
    TranslateEngine::Nllb,
    TranslateEngine::Ollama,
    TranslateEngine::Bing,
    TranslateEngine::Google,
];

impl TranslateEngine {
    pub fn id(self) -> &'static str {
        match self {
            Self::Nllb => "nllb-200",
            Self::Ollama => "ollama",
            Self::Bing => "bing",
            Self::Google => "google",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Nllb => "NLLB-200 本地模型",
            Self::Ollama => "Ollama / OpenAI 兼容服务",
            Self::Bing => "Bing 翻译（联网）",
            Self::Google => "Google 翻译（联网）",
        }
    }

    pub fn desc(self) -> &'static str {
        match self {
            Self::Nllb => "本地离线翻译 · 使用 CPU · 模型约 650 MB",
            Self::Ollama => "需自备服务和模型，翻译时将识别全文发送至所填地址",
            Self::Bing => "翻译时将识别全文发送至 Bing",
            Self::Google => "翻译时将识别全文发送至 Google",
        }
    }

    pub fn supports_daemon(self) -> bool {
        matches!(self, Self::Nllb)
    }

    pub fn installed(self) -> bool {
        root().is_ok_and(|dir| {
            managed(&dir.join(self.id()), self) && dir.join(self.id()).join("run.py").is_file()
        })
    }

    pub fn settings_path(self) -> Option<PathBuf> {
        Some(root().ok()?.join(self.id()).join("settings.json"))
    }
}

pub fn root() -> io::Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|p| p.join(".config/babry/translate"))
        .ok_or_else(|| io::Error::other("没有有效的 HOME 路径"))
}

fn managed(path: &Path, engine: TranslateEngine) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
        && fs::read_to_string(path.join(".babry-translate")).is_ok_and(|id| id == engine.id())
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

pub fn install(
    engine: TranslateEngine,
    mirrors: &OcrMirrors,
    mut progress: impl FnMut(Progress),
) -> io::Result<()> {
    let base = root()?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&base)?;
    let dest = base.join(engine.id());
    if dest.exists() && !managed(&dest, engine) {
        return Err(io::Error::other("安装目录已存在，未覆盖原文件"));
    }
    let work = tempfile::Builder::new()
        .prefix(".install-")
        .tempdir_in(&base)?;
    let script = work.path().join("install.py");
    let run_py = work.path().join("run.py");
    fs::write(&script, include_str!("../translate/install.py"))?;
    fs::write(&run_py, include_str!("../translate/run.py"))?;

    let mut cmd = Command::new("python3");
    cmd.args(["-I"])
        .arg(&script)
        .arg(engine.id())
        .arg(&dest)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(pip) = &mirrors.pip {
        cmd.env("BABRY_PIP_MIRROR", pip);
    }
    if let Some(hf) = &mirrors.hf {
        cmd.env("BABRY_HF_MIRROR", hf);
    }
    let mut child = cmd.spawn().map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("无法启动翻译安装器，请检查 Python 3：{e}"),
        )
    })?;
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines() {
            if let Ok(line) = line
                && let Some(p) = Progress::parse(&line)
            {
                progress(p);
            }
        }
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let msg = err
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("安装失败");
        return Err(io::Error::other(msg.to_owned()));
    }
    Ok(())
}

pub fn sync_installed_scripts() {
    let Ok(base) = root() else { return };
    let bundled = include_str!("../translate/run.py");
    for engine in TRANSLATE_ENGINES {
        let dir = base.join(engine.id());
        if !managed(&dir, engine) {
            continue;
        }
        let target = dir.join("run.py");
        if !target.is_file() {
            continue;
        }
        if fs::read_to_string(&target).ok().as_deref() == Some(bundled) {
            continue;
        }
        if let Ok(mut tmp) = tempfile::NamedTempFile::new_in(&dir) {
            use std::{io::Write, os::unix::fs::PermissionsExt};
            if tmp.write_all(bundled.as_bytes()).is_ok()
                && tmp.as_file().sync_all().is_ok()
                && fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).is_ok()
            {
                let _ = tmp.persist(&target);
            }
        }
    }
}

pub fn remove(engine: TranslateEngine) -> io::Result<()> {
    let dir = root()?.join(engine.id());
    if !managed(&dir, engine) {
        return Ok(());
    }
    if engine.supports_daemon() {
        let _ = babry::translate_worker::stop_builtin(&dir);
    }
    fs::remove_dir_all(&dir)
}

fn extract_json_string(raw: &str, key: &str) -> Option<String> {
    let pattern = format!("\"{key}\"");
    let pos = raw.find(&pattern)? + pattern.len();
    let rest = raw[pos..].trim_start().strip_prefix(':')?.trim_start();
    let mut chars = rest.strip_prefix('"')?.chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                other => out.push(other),
            },
            '"' => return Some(out),
            other => out.push(other),
        }
    }
    None
}

fn escape_json(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn read_ollama_settings() -> (String, String) {
    let default = ("http://127.0.0.1:11434".to_owned(), "qwen2.5:3b".to_owned());
    let Some(path) = TranslateEngine::Ollama.settings_path() else {
        return default;
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return default;
    };
    let url = extract_json_string(&raw, "url").unwrap_or(default.0);
    let model = extract_json_string(&raw, "model").unwrap_or(default.1);
    (url, model)
}

pub fn save_ollama_settings(url: &str, model: &str) -> Result<(), String> {
    let path = TranslateEngine::Ollama
        .settings_path()
        .ok_or("找不到 Ollama 配置路径")?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let body = format!(
        "{{\n  \"url\": \"{}\",\n  \"model\": \"{}\"\n}}\n",
        escape_json(url.trim()),
        escape_json(model.trim())
    );
    fs::write(path, body).map_err(|e| e.to_string())
}
