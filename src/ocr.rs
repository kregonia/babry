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
    os::unix::{fs::OpenOptionsExt, net::UnixStream},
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
    fn write(bytes: &[u8]) -> Result<Self, String> {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let seq = OCR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = base.join(format!("babry-ocr-{}-{seq}.png", std::process::id()));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .map_err(|error| format!("无法创建 OCR 临时图片: {error}"))?;
        if let Err(error) = file.write_all(bytes) {
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(format!("写入 OCR 临时图片失败: {error}"));
        }
        Ok(Self { path })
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
    if let Some(socket) = &config.socket {
        let temp = TempPng::write(&png_bytes)?;
        return run_socket(socket, &temp.path, width, height, config);
    }
    let Some(command) = &config.command else {
        return Err("未配置 OCR 后端".into());
    };
    run_command(command, png_bytes, width, height, config)
}

fn run_socket(
    socket_path: &Path,
    image_path: &Path,
    width: u32,
    height: u32,
    config: &OcrConfig,
) -> Result<OcrResult, String> {
    let mut stream = UnixStream::connect(socket_path)
        .map_err(|error| format!("连接 OCR 服务失败 {}: {error}", socket_path.display()))?;
    let timeout = Duration::from_millis(config.timeout_ms.max(1));
    stream
        .set_read_timeout(Some(timeout))
        .and_then(|()| stream.set_write_timeout(Some(timeout)))
        .map_err(|error| error.to_string())?;
    let request = json!({
        "version": 1,
        "image_path": image_path.to_string_lossy(),
        "width": width,
        "height": height,
    });
    writeln!(stream, "{request}").map_err(|error| format!("发送 OCR 请求失败: {error}"))?;
    stream
        .flush()
        .map_err(|error| format!("发送 OCR 请求失败: {error}"))?;
    let _ = stream.shutdown(Shutdown::Write);
    let mut response = String::new();
    stream
        .take(MAX_OUTPUT_BYTES)
        .read_to_string(&mut response)
        .map_err(|error| format!("读取 OCR 响应失败: {error}"))?;
    parse_output(&response, config.format)
}

fn run_command(
    spec: &OcrCommand,
    png_bytes: Vec<u8>,
    width: u32,
    height: u32,
    config: &OcrConfig,
) -> Result<OcrResult, String> {
    let temp = if config.input == OcrInput::File {
        Some(TempPng::write(&png_bytes)?)
    } else {
        None
    };
    let mut cmd = build_command(
        spec,
        temp.as_ref().map(|file| file.path.as_path()),
        config.input,
    )?;
    cmd.env("BABRY_OCR_WIDTH", width.to_string())
        .env("BABRY_OCR_HEIGHT", height.to_string())
        .env("BABRY_OCR_FORMAT", "png")
        .stdin(if config.input == OcrInput::Stdin {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(file) = &temp {
        cmd.env("BABRY_OCR_IMAGE", &file.path);
    }

    let mut child = cmd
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

    let deadline = Instant::now() + Duration::from_millis(config.timeout_ms.max(1));
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(handle) = stdin_writer {
                    let _ = handle.join();
                }
                if let Some(handle) = stdout_reader {
                    let _ = handle.join();
                }
                if let Some(handle) = stderr_reader {
                    let _ = handle.join();
                }
                return Err(format!("OCR 识别超时（超过 {} ms）", config.timeout_ms));
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(error) => return Err(format!("等待 OCR 进程失败: {error}")),
        }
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
