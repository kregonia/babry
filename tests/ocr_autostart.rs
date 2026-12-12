//! 在私有配置和 socket 目录启动真实 daemon。测试命令只操作临时标志文件，
//! 不连接桌面、不下载模型，也不会读写用户的 OCR 进程。
use std::{
    fs,
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn daemon_respects_autostart_and_leaves_external_services_alone() {
    for (settings, external, expected) in [
        ("", false, "start stop "),
        ("autostart = true", false, "start stop "),
        ("autostart = false", false, ""),
        ("background = false", false, ""),
        ("autostart = true\nenabled = false", false, ""),
        ("autostart = true", true, ""),
        ("autostart = false", true, ""),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let config = home.join("babry/config.toml");
        fs::create_dir(home.join("babry")).unwrap();
        let text = format!(
            r#"[ocr]
command = "reader"
{settings}
start_command = 'printf "start " >> "$HOME/events" && touch "$HOME/running"'
kill_command = 'printf "stop " >> "$HOME/events" && rm "$HOME/running"'
status_command = 'test -f "$HOME/running"'
"#
        );
        fs::write(&config, &text).unwrap();
        if external {
            fs::write(home.join("running"), "").unwrap();
        }
        let command = |arg: &str| {
            let mut c = Command::new(env!("CARGO_BIN_EXE_babry"));
            c.arg(arg)
                .env("HOME", home)
                .env("XDG_RUNTIME_DIR", home)
                .env("XDG_CONFIG_HOME", home)
                .env("XDG_SESSION_TYPE", "wayland")
                .env("WAYLAND_DISPLAY", "test-ocr")
                .env("BABRY_NO_DESKTOP_INSTALL", "1")
                .env("BABRY_NO_TRAY", "1")
                .env_remove("BABRY_MEMORY_LIMITS");
            c
        };
        let mut daemon = Daemon(command("--daemon").spawn().unwrap());
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let status = command("--daemon-status").output().unwrap();
            if String::from_utf8_lossy(&status.stdout).contains("空闲") {
                break;
            }
            assert!(Instant::now() < until && daemon.0.try_wait().unwrap().is_none());
            thread::sleep(Duration::from_millis(15));
        }
        // 立即退出，覆盖异步启动和停止请求重叠的情形。
        assert!(command("--stop-daemon").output().unwrap().status.success());
        assert!(daemon.0.wait().unwrap().success());
        assert_eq!(
            fs::read_to_string(home.join("events")).unwrap_or_default(),
            expected,
            "settings={settings:?}, external={external}"
        );
        assert_eq!(home.join("running").exists(), external);
        assert_eq!(fs::read_to_string(&config).unwrap(), text);
    }
}
