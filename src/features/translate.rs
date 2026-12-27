//! 翻译协议执行器（`babry-translate/v1`）：支持本地 Unix Domain Socket 常驻服务
//! 与外部命令（stdin JSON / 纯文本），兼容 JSON 与纯文本响应。
use crate::config::{OcrCommand, TranslateConfig, TranslateFormat, TranslateInput};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::Shutdown,
    os::unix::{net::UnixStream, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const MAX_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;
const MAX_STDERR_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslateRequest {
    pub text: String,
    pub source_lang: String,
    pub target_lang: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslateResult {
    pub text: String,
    pub detected_source_lang: Option<String>,
    pub target_lang: String,
}

struct Deadline {
    start: Instant,
    timeout: Duration,
}

impl Deadline {
    fn new(config: &TranslateConfig) -> Self {
        Self {
            start: Instant::now(),
            timeout: Duration::from_millis(config.timeout_ms.max(100)),
        }
    }

    fn remaining(&self) -> Result<Duration, String> {
        let left = self.timeout.saturating_sub(self.start.elapsed());
        if left.is_zero() {
            Err(format!("翻译超时（超过 {} ms）", self.timeout.as_millis()))
        } else {
            Ok(left)
        }
    }
}

fn retry_io(error: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    matches!(
        error.kind(),
        ErrorKind::Interrupted | ErrorKind::WouldBlock | ErrorKind::TimedOut
    )
}

fn connect_socket(path: &Path, deadline: &Deadline) -> Result<UnixStream, String> {
    use rustix::net::{
        AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with,
    };
    let error = |err| format!("连接翻译服务失败 {}: {err}", path.display());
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

fn build_json_payload(request: &TranslateRequest) -> String {
    json!({
        "protocol": "babry-translate/v1",
        "version": 1,
        "action": "translate",
        "text": request.text,
        "source_lang": request.source_lang,
        "target_lang": request.target_lang,
    })
    .to_string()
}

/// 按配置执行翻译请求并返回译文。
pub fn run(request: &TranslateRequest, config: &TranslateConfig) -> Result<TranslateResult, String> {
    if request.text.trim().is_empty() {
        return Ok(TranslateResult {
            text: String::new(),
            detected_source_lang: None,
            target_lang: request.target_lang.clone(),
        });
    }
    let deadline = Deadline::new(config);
    if let Some(socket) = &config.socket {
        return run_socket(socket, request, config, &deadline);
    }
    let Some(command) = &config.command else {
        return Err("未配置翻译后端".into());
    };
    run_command(command, request, config, &deadline)
}

fn run_socket(
    socket_path: &Path,
    request: &TranslateRequest,
    config: &TranslateConfig,
    deadline: &Deadline,
) -> Result<TranslateResult, String> {
    let mut stream = connect_socket(socket_path, deadline)?;
    let payload = format!("{}\n", build_json_payload(request));
    let mut pending = payload.as_bytes();
    while !pending.is_empty() {
        stream
            .set_write_timeout(Some(deadline.remaining()?))
            .map_err(|e| e.to_string())?;
        match stream.write(pending) {
            Ok(0) => return Err("翻译服务已断开".into()),
            Ok(n) => pending = &pending[n..],
            Err(e) if retry_io(&e) => continue,
            Err(e) => return Err(format!("发送翻译请求失败: {e}")),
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
                return Err("翻译响应超过 4 MiB".into());
            }
            Ok(n) => response.extend_from_slice(&buf[..n]),
            Err(e) if retry_io(&e) => continue,
            Err(e) => return Err(format!("读取翻译响应失败: {e}")),
        }
    }
    deadline.remaining()?;
    parse_output(
        std::str::from_utf8(&response).map_err(|e| e.to_string())?,
        config.format,
        &request.target_lang,
    )
}

fn replace_placeholders(raw: &str, request: &TranslateRequest) -> String {
    raw.replace("{source}", &request.source_lang)
        .replace("{target}", &request.target_lang)
}

fn build_command(spec: &OcrCommand, request: &TranslateRequest) -> Result<Command, String> {
    match spec {
        OcrCommand::Args(args) => {
            let Some((program, rest)) = args.split_first() else {
                return Err("翻译命令为空".into());
            };
            let mut cmd = Command::new(replace_placeholders(program, request));
            for arg in rest {
                cmd.arg(replace_placeholders(arg, request));
            }
            Ok(cmd)
        }
        OcrCommand::Shell(script) => {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", script]);
            Ok(cmd)
        }
    }
}

fn run_command(
    spec: &OcrCommand,
    request: &TranslateRequest,
    config: &TranslateConfig,
    deadline: &Deadline,
) -> Result<TranslateResult, String> {
    deadline.remaining()?;
    let mut cmd = build_command(spec, request)?;
    let stdin_bytes = match config.input {
        TranslateInput::Json => format!("{}\n", build_json_payload(request)).into_bytes(),
        TranslateInput::Text => request.text.as_bytes().to_vec(),
    };
    cmd.env(
        "BABRY_TRANSLATE_BACKGROUND",
        if crate::translate_worker::Worker::use_background(config) {
            "1"
        } else {
            "0"
        },
    )
    .env("BABRY_TRANSLATE_SOURCE", &request.source_lang)
    .env("BABRY_TRANSLATE_TARGET", &request.target_lang)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let mut child = cmd
        .process_group(0)
        .spawn()
        .map_err(|e| format!("无法启动翻译命令: {e}"))?;

    let stdin_writer = child.stdin.take().map(|mut stdin| {
        thread::spawn(move || {
            let _ = stdin.write_all(&stdin_bytes);
        })
    });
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
        if stdin_writer.as_ref().is_none_or(|t| t.is_finished())
            && stdout_reader.as_ref().is_none_or(|t| t.is_finished())
            && stderr_reader.as_ref().is_none_or(|t| t.is_finished())
            && let Some(status) = child
                .try_wait()
                .map_err(|e| format!("等待翻译进程失败: {e}"))?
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
            Some(line) => format!("翻译执行失败: {line}"),
            None => format!("翻译执行失败 ({status})"),
        });
    }
    parse_output(&stdout_text, config.format, &request.target_lang)
}

fn parse_json(trimmed: &str, default_target: &str) -> Result<TranslateResult, String> {
    let value: Value =
        serde_json::from_str(trimmed).map_err(|e| format!("翻译 JSON 解析失败: {e}"))?;
    let obj = value
        .as_object()
        .ok_or_else(|| "翻译 JSON 顶层必须是对象".to_string())?;
    if let Some(err) = obj.get("error").and_then(Value::as_str)
        && !err.trim().is_empty()
    {
        return Err(err.trim().to_owned());
    }
    let text = obj
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| "翻译 JSON 缺少 text 字段".to_string())?
        .trim_end_matches('\n')
        .to_owned();
    let detected_source_lang = obj
        .get("detected_source_lang")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let target_lang = obj
        .get("target_lang")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_target)
        .to_owned();
    Ok(TranslateResult {
        text,
        detected_source_lang,
        target_lang,
    })
}

pub fn parse_output(
    raw: &str,
    format: TranslateFormat,
    default_target: &str,
) -> Result<TranslateResult, String> {
    let trimmed = raw.trim_end_matches(['\r', '\n']);
    match format {
        TranslateFormat::Text => Ok(TranslateResult {
            text: trimmed.to_owned(),
            detected_source_lang: None,
            target_lang: default_target.to_owned(),
        }),
        TranslateFormat::Json => parse_json(trimmed, default_target),
        TranslateFormat::Auto => {
            let lead = trimmed.trim_start();
            if lead.starts_with('{')
                && let Ok(parsed) = parse_json(trimmed, default_target)
            {
                return Ok(parsed);
            }
            if lead.starts_with('{')
                && let Ok(v) = serde_json::from_str::<Value>(trimmed)
                && let Some(err) = v.get("error").and_then(Value::as_str)
                && !err.trim().is_empty()
            {
                return Err(err.trim().to_owned());
            }
            Ok(TranslateResult {
                text: trimmed.to_owned(),
                detected_source_lang: None,
                target_lang: default_target.to_owned(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn socket_json_and_error_responses_work() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("tr.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let server = thread::spawn(move || {
            for i in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req = String::new();
                stream.read_to_string(&mut req).unwrap();
                assert!(req.contains("babry-translate/v1"));
                let resp = if i == 0 {
                    r#"{"protocol":"babry-translate/v1","version":1,"text":"你好世界","detected_source_lang":"en","target_lang":"zh-CN"}"#
                } else {
                    r#"{"protocol":"babry-translate/v1","version":1,"text":"","error":"模型未就绪"}"#
                };
                stream.write_all(resp.as_bytes()).unwrap();
            }
        });
        let cfg = TranslateConfig {
            socket: Some(sock),
            ..Default::default()
        };
        let req = TranslateRequest {
            text: "Hello world".into(),
            source_lang: "auto".into(),
            target_lang: "zh-CN".into(),
        };
        let ok = run(&req, &cfg).unwrap();
        assert_eq!(ok.text, "你好世界");
        assert_eq!(ok.detected_source_lang.as_deref(), Some("en"));
        assert_eq!(run(&req, &cfg).unwrap_err(), "模型未就绪");
        server.join().unwrap();
    }

    #[test]
    fn command_supports_text_stdin_and_auto_fallback() {
        let cfg = TranslateConfig {
            command: Some(OcrCommand::Shell(
                r#"printf '[%s->%s] ' "$BABRY_TRANSLATE_SOURCE" "$BABRY_TRANSLATE_TARGET"; cat"#.into(),
            )),
            input: TranslateInput::Text,
            format: TranslateFormat::Auto,
            ..Default::default()
        };
        let req = TranslateRequest {
            text: "Test".into(),
            source_lang: "en".into(),
            target_lang: "zh-CN".into(),
        };
        let res = run(&req, &cfg).unwrap();
        assert_eq!(res.text, "[en->zh-CN] Test");
    }

    #[test]
    fn command_enforces_timeout() {
        let cfg = TranslateConfig {
            command: Some(OcrCommand::Shell("sleep 5".into())),
            timeout_ms: 150,
            ..Default::default()
        };
        let req = TranslateRequest {
            text: "Hello".into(),
            source_lang: "auto".into(),
            target_lang: "zh-CN".into(),
        };
        let err = run(&req, &cfg).unwrap_err();
        assert!(err.contains("超时"), "{err}");
    }
}
