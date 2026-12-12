//! OCR 协议执行器：支持外部命令（文件 / stdin）与本地 Unix Domain Socket 常驻服务，
//! 解析纯文本或 `babry-ocr/v1` JSON（含文本框坐标）。
use crate::{
    config::{OcrCommand, OcrConfig, OcrFormat, OcrInput},
    core::RectPx,
};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    net::Shutdown,
    os::unix::{fs::OpenOptionsExt, net::UnixStream, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

const MAX_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;
const MAX_STDERR_BYTES: u64 = 64 * 1024;

static OCR_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq)]
pub struct OcrBlock {
    pub text: String,
    pub rect: RectPx,
    pub confidence: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OcrResult {
    pub text: String,
    pub blocks: Vec<OcrBlock>,
}

struct TempPng {
    path: PathBuf,
}

impl TempPng {
    fn encode(encode: impl FnOnce(&mut dyn Write) -> Result<(), String>) -> Result<Self, String> {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let seq = OCR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = base.join(format!("babry-ocr-{}-{seq}.png", std::process::id()));
        let file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .map_err(|error| format!("无法创建 OCR 临时图片: {error}"))?;
        let temp = Self { path };
        let mut writer = std::io::BufWriter::new(file);
        encode(&mut writer)?;
        writer
            .flush()
            .map_err(|e| format!("写入 OCR 临时图片失败: {e}"))?;
        Ok(temp)
    }
}

impl Drop for TempPng {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// 按配置执行 OCR 请求并返回识别文本及可选坐标框。
pub fn run(
    png_bytes: Vec<u8>,
    width: u32,
    height: u32,
    config: &OcrConfig,
) -> Result<OcrResult, String> {
    if config.socket.is_none() && config.input == OcrInput::Stdin {
        let spec = config.command.as_ref().ok_or("未配置 OCR 后端")?;
        return run_command(
            spec,
            None,
            png_bytes,
            width,
            height,
            config,
            &Deadline::new(config),
        );
    }
    run_encoded(width, height, config, |out| {
        out.write_all(&png_bytes).map_err(|e| e.to_string())
    })
}

/// 文件和 socket 直接写入私有临时文件，长图不必再持有一份完整的 PNG。
pub(crate) fn run_encoded(
    width: u32,
    height: u32,
    config: &OcrConfig,
    encode: impl FnOnce(&mut dyn Write) -> Result<(), String>,
) -> Result<OcrResult, String> {
    let deadline = Deadline::new(config);
    if let Some(socket) = &config.socket {
        let temp = TempPng::encode(encode)?;
        return run_socket(socket, &temp.path, width, height, config, &deadline);
    }
    let Some(command) = &config.command else {
        return Err("未配置 OCR 后端".into());
    };
    match config.input {
        OcrInput::File => {
            let temp = TempPng::encode(encode)?;
            run_command(
                command,
                Some(&temp.path),
                Vec::new(),
                width,
                height,
                config,
                &deadline,
            )
        }
        OcrInput::Stdin => {
            let mut bytes = Vec::new();
            encode(&mut bytes)?;
            run_command(command, None, bytes, width, height, config, &deadline)
        }
    }
}

struct Deadline {
    start: Instant,
    timeout: Duration,
}

impl Deadline {
    fn new(config: &OcrConfig) -> Self {
        Self {
            start: Instant::now(),
            timeout: Duration::from_millis(config.timeout_ms.max(1)),
        }
    }

    fn remaining(&self) -> Result<Duration, String> {
        let left = self.timeout.saturating_sub(self.start.elapsed());
        if left.is_zero() {
            Err(format!(
                "OCR 识别超时（超过 {} ms）",
                self.timeout.as_millis()
            ))
        } else {
            Ok(left)
        }
    }
}

// Linux 的 Unix socket 在连接队列满时返回 EAGAIN，阻塞连接则可能无限等待。
fn connect_socket(path: &Path, deadline: &Deadline) -> Result<UnixStream, String> {
    use rustix::net::{
        AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with,
    };
    let error = |err| format!("连接 OCR 服务失败 {}: {err}", path.display());
    let addr = SocketAddrUnix::new(path).map_err(error)?;
    let fd = socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        None,
    )
    .map_err(error)?;
    loop {
        let left = deadline.remaining()?;
        match connect(&fd, &addr) {
            Ok(()) => break,
            Err(rustix::io::Errno::AGAIN) => thread::sleep(left.min(Duration::from_millis(5))),
            Err(e) => return Err(error(e)),
        }
    }
    let stream = UnixStream::from(fd);
    stream.set_nonblocking(false).map_err(|e| e.to_string())?;
    Ok(stream)
}

fn run_socket(
    socket_path: &Path,
    image_path: &Path,
    width: u32,
    height: u32,
    config: &OcrConfig,
    deadline: &Deadline,
) -> Result<OcrResult, String> {
    let mut stream = connect_socket(socket_path, deadline)?;
    let request = json!({
        "version": 1,
        "image_path": image_path.to_string_lossy(),
        "width": width,
        "height": height,
    });
    let request = format!("{request}\n");
    let mut pending = request.as_bytes();
    while !pending.is_empty() {
        stream
            .set_write_timeout(Some(deadline.remaining()?))
            .map_err(|e| e.to_string())?;
        match stream.write(pending) {
            Ok(0) => return Err("OCR 服务已断开".into()),
            Ok(n) => pending = &pending[n..],
            Err(e) if retry_io(&e) => continue,
            Err(e) => return Err(format!("发送 OCR 请求失败: {e}")),
        }
    }
    let _ = stream.shutdown(Shutdown::Write);
    let mut response = Vec::new();
    let mut buf = [0; 8192];
    loop {
        stream
            .set_read_timeout(Some(deadline.remaining()?))
            .map_err(|e| e.to_string())?;
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) if response.len() + n > MAX_OUTPUT_BYTES as usize => {
                return Err("OCR 响应超过 4 MiB".into());
            }
            Ok(n) => response.extend_from_slice(&buf[..n]),
            Err(e) if retry_io(&e) => continue,
            Err(e) => return Err(format!("读取 OCR 响应失败: {e}")),
        }
    }
    deadline.remaining()?;
    parse_output(
        std::str::from_utf8(&response).map_err(|e| e.to_string())?,
        config.format,
    )
}

fn retry_io(error: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    matches!(
        error.kind(),
        ErrorKind::Interrupted | ErrorKind::WouldBlock | ErrorKind::TimedOut
    )
}

fn run_command(
    spec: &OcrCommand,
    image_path: Option<&Path>,
    png_bytes: Vec<u8>,
    width: u32,
    height: u32,
    config: &OcrConfig,
    deadline: &Deadline,
) -> Result<OcrResult, String> {
    deadline.remaining()?;
    let mut cmd = build_command(spec, image_path, config.input)?;
    cmd.env(
        "BABRY_OCR_BACKGROUND",
        if crate::ocr_worker::Worker::use_background(config) {
            "1"
        } else {
            "0"
        },
    )
    .env("BABRY_OCR_WIDTH", width.to_string())
    .env("BABRY_OCR_HEIGHT", height.to_string())
    .env("BABRY_OCR_FORMAT", "png")
    .stdin(if config.input == OcrInput::Stdin {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    if let Some(path) = image_path {
        cmd.env("BABRY_OCR_IMAGE", path);
    }

    // 外部脚本可能再启动 OCR 引擎，超时时应一并结束同组进程。
    let mut child = cmd
        .process_group(0)
        .spawn()
        .map_err(|error| format!("无法启动 OCR 命令: {error}"))?;

    let stdin_writer = if config.input == OcrInput::Stdin {
        child.stdin.take().map(|mut stdin| {
            thread::spawn(move || {
                let _ = stdin.write_all(&png_bytes);
            })
        })
    } else {
        None
    };
    let stdout_reader = child.stdout.take().map(|stdout| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.take(MAX_OUTPUT_BYTES).read_to_end(&mut buf);
            buf
        })
    });
    let stderr_reader = child.stderr.take().map(|stderr| {
        thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stderr.take(MAX_STDERR_BYTES).read_to_end(&mut buf);
            buf
        })
    });

    let status = loop {
        // 所有管道关闭后才回收组长，避免 shell 已退出但孙进程仍持有管道，
        // 同时保证发送组信号时组长 PID 尚未被复用。
        if stdin_writer.as_ref().is_none_or(|t| t.is_finished())
            && stdout_reader.as_ref().is_none_or(|t| t.is_finished())
            && stderr_reader.as_ref().is_none_or(|t| t.is_finished())
            && let Some(status) = child
                .try_wait()
                .map_err(|e| format!("等待 OCR 进程失败: {e}"))?
        {
            break status;
        }
        let remaining = match deadline.remaining() {
            Ok(left) => left,
            Err(error) => {
                // SAFETY: process_group(0) 让此子进程独占新进程组，尚未回收组长。
                if unsafe { libc::killpg(child.id() as libc::pid_t, libc::SIGKILL) } != 0 {
                    let _ = child.kill();
                }
                let _ = child.wait();
                // 独立会话中的进程仍可能持有管道，超时后不再无限等待 I/O 线程。
                return Err(error);
            }
        };
        thread::sleep(Duration::from_millis(20).min(remaining));
    };

    if let Some(handle) = stdin_writer {
        let _ = handle.join();
    }
    let stdout_bytes = stdout_reader
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let stderr_bytes = stderr_reader
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();

    let stdout_text = String::from_utf8_lossy(&stdout_bytes).into_owned();
    let stderr_text = String::from_utf8_lossy(&stderr_bytes);
    if !status.success() {
        let detail = stderr_text
            .lines()
            .chain(stdout_text.lines())
            .map(str::trim)
            .find(|line| !line.is_empty());
        return Err(match detail {
            Some(line) => format!("OCR 执行失败: {line}"),
            None => format!("OCR 执行失败 ({status})"),
        });
    }
    parse_output(&stdout_text, config.format)
}

fn build_command(
    spec: &OcrCommand,
    image_path: Option<&Path>,
    input: OcrInput,
) -> Result<Command, String> {
    match spec {
        OcrCommand::Args(args) => {
            let Some((program, rest)) = args.split_first() else {
                return Err("OCR 命令不能为空".into());
            };
            let mut cmd = Command::new(program);
            if let Some(path) = image_path
                && input == OcrInput::File
            {
                let path_str = path.to_string_lossy();
                let mut replaced = false;
                for arg in rest {
                    if arg.contains("{image}") {
                        cmd.arg(arg.replace("{image}", &path_str));
                        replaced = true;
                    } else {
                        cmd.arg(arg);
                    }
                }
                if !replaced {
                    cmd.arg(path);
                }
            } else {
                cmd.args(rest);
            }
            Ok(cmd)
        }
        OcrCommand::Shell(script) => {
            let mut cmd = Command::new("sh");
            if let Some(path) = image_path
                && input == OcrInput::File
            {
                let resolved = if script.contains("{image}") {
                    script.replace("{image}", "\"$1\"")
                } else {
                    script.clone()
                };
                cmd.args(["-c", &resolved, "babry-ocr"]).arg(path);
            } else {
                cmd.args(["-c", script]);
            }
            Ok(cmd)
        }
    }
}

pub fn parse_output(raw: &str, format: OcrFormat) -> Result<OcrResult, String> {
    let trimmed = raw.trim();
    match format {
        OcrFormat::Text => Ok(plain_result(raw)),
        OcrFormat::Json => parse_json_output(trimmed),
        OcrFormat::Auto => {
            if trimmed.starts_with('{')
                && let Ok(parsed) = parse_json_output(trimmed)
            {
                return Ok(parsed);
            }
            Ok(plain_result(raw))
        }
    }
}

fn plain_result(raw: &str) -> OcrResult {
    OcrResult {
        text: raw.trim_end_matches(&['\r', '\n'][..]).to_string(),
        blocks: Vec::new(),
    }
}

fn parse_json_output(trimmed: &str) -> Result<OcrResult, String> {
    let value: Value =
        serde_json::from_str(trimmed).map_err(|error| format!("解析 OCR JSON 失败: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "OCR JSON 根节点必须是对象".to_string())?;
    if let Some(error) = object
        .get("error")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
    {
        return Err(error.to_string());
    }
    let mut blocks = Vec::new();
    if let Some(items) = object.get("blocks").and_then(Value::as_array) {
        for item in items {
            let Some(text) = item.get("text").and_then(Value::as_str) else {
                continue;
            };
            let Some(coords) = item.get("box").and_then(Value::as_array) else {
                continue;
            };
            if coords.len() != 4 {
                continue;
            }
            let (Some(x), Some(y), Some(w), Some(h)) = (
                coords[0].as_f64(),
                coords[1].as_f64(),
                coords[2].as_f64(),
                coords[3].as_f64(),
            ) else {
                continue;
            };
            let width = w.round().max(0.0) as u32;
            let height = h.round().max(0.0) as u32;
            if width == 0 || height == 0 {
                continue;
            }
            let confidence = item
                .get("confidence")
                .and_then(Value::as_f64)
                .map(|v| v as f32);
            blocks.push(OcrBlock {
                text: text.to_string(),
                rect: RectPx::new(x.round() as i32, y.round() as i32, width, height),
                confidence,
            });
        }
    }
    let text = match object.get("text").and_then(Value::as_str) {
        Some(text) => text.to_string(),
        None => blocks
            .iter()
            .map(|block| block.text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    };
    Ok(OcrResult { text, blocks })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn parses_plain_text_and_json_blocks_with_fallback() {
        let plain = parse_output("hello\nworld\n", OcrFormat::Auto).unwrap();
        assert_eq!(plain.text, "hello\nworld");
        assert!(plain.blocks.is_empty());

        let json_blocks = r#"{
            "version": 1,
            "blocks": [
                {"text": "第一行", "box": [10, 20, 120, 28], "confidence": 0.98},
                {"text": "第二行", "box": [10.4, 56.2, 95.6, 24.1]}
            ]
        }"#;
        let parsed = parse_output(json_blocks, OcrFormat::Auto).unwrap();
        assert_eq!(parsed.text, "第一行\n第二行");
        assert_eq!(parsed.blocks.len(), 2);
        assert_eq!(parsed.blocks[0].rect, RectPx::new(10, 20, 120, 28));
        assert_eq!(parsed.blocks[1].rect, RectPx::new(10, 56, 96, 24));

        let err_json = r#"{"version":1,"error":"模型未加载"}"#;
        assert_eq!(
            parse_output(err_json, OcrFormat::Json).unwrap_err(),
            "模型未加载"
        );
        assert!(parse_output("not json", OcrFormat::Json).is_err());
    }

    #[test]
    fn command_runner_supports_file_stdin_and_timeout() {
        let cfg_file = OcrConfig {
            enabled: Some(true),
            command: Some(OcrCommand::Shell(
                "test -s \"$1\" && printf '{\"version\":1,\"text\":\"ok\",\"blocks\":[{\"text\":\"ok\",\"box\":[4,5,30,12]}]}'".into(),
            )),
            ..Default::default()
        };
        let res = run(vec![1, 2, 3, 4], 100, 50, &cfg_file).unwrap();
        assert_eq!(res.text, "ok");
        assert_eq!(res.blocks.len(), 1);

        let cfg_stdin = OcrConfig {
            enabled: Some(true),
            command: Some(OcrCommand::Args(vec!["cat".into()])),
            input: OcrInput::Stdin,
            format: OcrFormat::Text,
            ..Default::default()
        };
        let res = run(b"hello-ocr\n".to_vec(), 100, 50, &cfg_stdin).unwrap();
        assert_eq!(res.text, "hello-ocr");

        let cfg_timeout = OcrConfig {
            enabled: Some(true),
            command: Some(OcrCommand::Args(vec!["sleep".into(), "2".into()])),
            timeout_ms: 80,
            ..Default::default()
        };
        assert!(run(vec![1, 2, 3], 10, 10, &cfg_timeout).is_err());
    }

    #[test]
    fn timeout_includes_shell_descendants_holding_pipes() {
        for script in ["sleep 2; echo done", "sleep 2 & exit 0"] {
            let cfg = OcrConfig {
                command: Some(OcrCommand::Shell(script.into())),
                input: OcrInput::Stdin,
                timeout_ms: 80,
                ..Default::default()
            };
            let start = Instant::now();
            let err = run(vec![1], 1, 1, &cfg).unwrap_err();
            assert!(err.contains("超时"), "{err}");
            assert!(
                start.elapsed() < Duration::from_secs(1),
                "{script} elapsed {:?}",
                start.elapsed()
            );
        }
    }

    #[test]
    fn socket_progress_does_not_extend_deadline() {
        assert_eq!(OcrConfig::default().timeout_ms, 3000);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("slow.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let server = thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            conn.read_to_end(&mut Vec::new()).unwrap();
            for _ in 0..12 {
                if conn.write_all(b"x").is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(30));
            }
        });
        let config = OcrConfig {
            socket: Some(path),
            timeout_ms: 120,
            ..Default::default()
        };
        let err = run(vec![1], 10, 10, &config).unwrap_err();
        assert!(err.contains("超时"), "{err}");
        server.join().unwrap();
    }

    #[test]
    fn unix_socket_runner_exchanges_json_request_and_response() {
        let dir = tempfile::tempdir().unwrap();
        let sock_path = dir.path().join("ocr.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut req = String::new();
            stream.read_to_string(&mut req).unwrap();
            let value: Value = serde_json::from_str(req.trim()).unwrap();
            assert_eq!(value["version"], 1);
            assert_eq!(value["width"], 320);
            assert_eq!(value["height"], 180);
            let img_path = PathBuf::from(value["image_path"].as_str().unwrap());
            assert!(img_path.is_file());
            writeln!(
                stream,
                "{{\"version\":1,\"text\":\"socket-ok\",\"blocks\":[{{\"text\":\"socket-ok\",\"box\":[1,2,30,14]}}]}}"
            )
            .unwrap();
        });
        let cfg = OcrConfig {
            enabled: Some(true),
            socket: Some(sock_path),
            ..Default::default()
        };
        let res = run(b"png-bytes".to_vec(), 320, 180, &cfg).unwrap();
        assert_eq!(res.text, "socket-ok");
        assert_eq!(res.blocks.len(), 1);
        server.join().unwrap();
    }
}
