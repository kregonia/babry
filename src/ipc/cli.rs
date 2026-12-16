use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Region,
    Nudge(crate::nudge::Nudge),
    Screen,
    Gui,
    Settings,
    Pin(PathBuf),
    PinSurface(PathBuf),
    PinClipboard,
    Edit(PathBuf),
    EditTemp(PathBuf),
    DebugSelection {
        source: PathBuf,
        directory: PathBuf,
    },
    Help,
    Version,
    OnOutput {
        command: Box<Command>,
        name: String,
    },
    ListOutputs,
    ListThemes,
    Daemon,
    DaemonStatus,
    StopDaemon,
    InstallDesktop,
    Standalone(Box<Command>),
    WithSaveDir {
        command: Box<Command>,
        directory: PathBuf,
    },
    /// 内部命令：X11 剪贴板服务进程。
    X11Clipboard(PathBuf),
    /// 内部命令：X11 文本剪贴板服务进程。
    X11ClipboardText(PathBuf),
}

impl Command {
    fn is_capture(&self) -> bool {
        match self {
            Self::Region | Self::Screen => true,
            Self::OnOutput { command, .. }
            | Self::WithSaveDir { command, .. }
            | Self::Standalone(command) => command.is_capture(),
            _ => false,
        }
    }

    fn allows_save_dir(&self) -> bool {
        match self {
            Self::Region | Self::Screen | Self::Edit(_) | Self::EditTemp(_) => true,
            Self::OnOutput { command, .. }
            | Self::WithSaveDir { command, .. }
            | Self::Standalone(command) => command.allows_save_dir(),
            _ => false,
        }
    }
}

pub fn parse<I>(args: I) -> Result<Command, String>
where
    I: IntoIterator<Item = String>,
{
    let mut values: Vec<String> = args.into_iter().collect();
    if let Some(index) = values.iter().position(|arg| arg == "--save-dir") {
        if index + 1 >= values.len() {
            return Err("--save-dir 需要目录路径".into());
        }
        let directory = values.remove(index + 1);
        values.remove(index);
        if directory.is_empty()
            || directory.starts_with("--")
            || values.iter().any(|arg| arg == "--save-dir")
        {
            return Err("--save-dir 需要唯一且有效的目录路径".into());
        }
        let command = parse(values)?;
        if !command.allows_save_dir() {
            return Err("--save-dir 仅用于截图或编辑图片".into());
        }
        return Ok(Command::WithSaveDir {
            command: Box::new(command),
            directory: directory.into(),
        });
    }
    if let Some(index) = values.iter().position(|arg| arg == "--standalone") {
        values.remove(index);
        if values.iter().any(|arg| arg == "--standalone") {
            return Err("--standalone 不能重复".into());
        }
        let command = parse(values)?;
        if !command.is_capture() {
            return Err("--standalone 仅用于截图".into());
        }
        return Ok(Command::Standalone(Box::new(command)));
    }
    if let Some(index) = values.iter().position(|arg| arg == "--output") {
        if index + 1 >= values.len() {
            return Err("--output 需要显示器名称".into());
        }
        let name = values.remove(index + 1);
        values.remove(index);
        if name.is_empty() || name.starts_with("--") || values.iter().any(|arg| arg == "--output") {
            return Err("--output 需要唯一且有效的显示器名称".into());
        }
        let command = parse(values)?;
        if !matches!(
            command,
            Command::Region
                | Command::Screen
                | Command::Pin(_)
                | Command::PinSurface(_)
                | Command::PinClipboard
                | Command::Edit(_)
                | Command::EditTemp(_)
        ) {
            return Err("--output 仅用于截图、编辑或贴图".into());
        }
        return Ok(Command::OnOutput {
            command: Box::new(command),
            name,
        });
    }
    let mut args = values.into_iter();
    let _program = args.next();
    let Some(command) = args.next() else {
        return Ok(Command::Region);
    };

    match command.as_str() {
        "--nudge" => crate::nudge::Nudge::parse(&args.collect::<Vec<_>>()).map(Command::Nudge),
        "--region" | "--smart" | "--window" | "-r" | "-w" => ensure_no_extra(args, Command::Region),
        "--screen" | "-s" => ensure_no_extra(args, Command::Screen),
        "--pin" => {
            let path = args
                .next()
                .ok_or_else(|| "--pin 需要图片路径".to_string())?;
            ensure_no_extra(args, Command::Pin(PathBuf::from(path)))
        }
        "--pin-surface" => {
            let path = args
                .next()
                .ok_or_else(|| "--pin-surface 需要图片路径".to_string())?;
            ensure_no_extra(args, Command::PinSurface(PathBuf::from(path)))
        }
        "--pin-clipboard" => ensure_no_extra(args, Command::PinClipboard),
        "--edit" => {
            let path = args
                .next()
                .ok_or_else(|| "--edit 需要图片路径".to_string())?;
            ensure_no_extra(args, Command::Edit(PathBuf::from(path)))
        }
        "--edit-temp" => {
            let path = args
                .next()
                .ok_or_else(|| "--edit-temp 需要图片路径".to_string())?;
            ensure_no_extra(args, Command::EditTemp(PathBuf::from(path)))
        }
        "--debug-selection" => {
            let source = args
                .next()
                .ok_or_else(|| "--debug-selection 需要图片路径和输出目录".to_string())?;
            let directory = args
                .next()
                .ok_or_else(|| "--debug-selection 需要输出目录".to_string())?;
            ensure_no_extra(
                args,
                Command::DebugSelection {
                    source: source.into(),
                    directory: directory.into(),
                },
            )
        }
        "--x11-clipboard" => {
            let path = args
                .next()
                .ok_or_else(|| "--x11-clipboard 需要图片路径".to_string())?;
            ensure_no_extra(args, Command::X11Clipboard(PathBuf::from(path)))
        }
        "--x11-clipboard-text" => {
            let path = args
                .next()
                .ok_or_else(|| "--x11-clipboard-text 需要文本路径".to_string())?;
            ensure_no_extra(args, Command::X11ClipboardText(PathBuf::from(path)))
        }
        "--gui" => ensure_no_extra(args, Command::Gui),
        "--settings" | "--setting" => ensure_no_extra(args, Command::Settings),
        "--daemon" => ensure_no_extra(args, Command::Daemon),
        "--daemon-status" => ensure_no_extra(args, Command::DaemonStatus),
        "--stop-daemon" => ensure_no_extra(args, Command::StopDaemon),
        "--install-desktop" => ensure_no_extra(args, Command::InstallDesktop),
        "--list-outputs" => ensure_no_extra(args, Command::ListOutputs),
        "--list-themes" => ensure_no_extra(args, Command::ListThemes),
        "--version" | "-V" => ensure_no_extra(args, Command::Version),
        "--help" | "-h" => ensure_no_extra(args, Command::Help),
        unknown => Err(format!("未知参数: {unknown}\n\n{}", usage())),
    }
}

fn ensure_no_extra<I>(mut args: I, command: Command) -> Result<Command, String>
where
    I: Iterator<Item = String>,
{
    if let Some(extra) = args.next() {
        Err(format!("多余参数: {extra}\n\n{}", usage()))
    } else {
        Ok(command)
    }
}

pub fn usage() -> &'static str {
    "用法:\n  babry                    CV 智能区域截图\n  babry --gui              打开图形截图工作台\n  babry --settings         直接打开图形设置页\n  babry --region           CV 智能区域截图\n  babry --smart            CV 智能区域截图\n  babry --screen           全屏截图后进入编辑\n  babry --nudge move|expand|shrink left|right|up|down [PX]\n                           移动选区、扩展或收回指定边，默认 1 物理像素\n  babry --pin PATH         将图片作为屏幕贴图显示\n  babry --pin-clipboard    将剪贴板中的图片或文本作为屏幕贴图显示\n  babry --edit PATH        在编辑器中打开并标注已有图片\n  babry --debug-selection IMAGE DIR\n                           输出 CV 候选图和评分 JSON\n  babry --output NAME      在指定显示器截图、编辑或贴图\n  babry --list-outputs     列出显示器及逻辑尺寸、位置、缩放\n  babry --list-themes      以 JSON 列出已发现的主题包\n  babry --daemon           常驻后台，现有截图命令自动通过 IPC 唤起\n  babry --daemon-status    查询当前会话的后台状态\n  babry --stop-daemon      退出当前会话的后台\n  babry --install-desktop  生成或刷新系统应用快捷方式 (.desktop) 和图标\n  babry --standalone       跳过后台，单次截图后退出（可与 --screen/--output 组合）\n  babry --save-dir PATH    覆盖当前截图或编辑的保存目录（支持 %Y-%m-%d 等日期占位符）\n  babry --version          显示版本\n  babry --help             显示帮助"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_args(args: &[&str]) -> Result<Command, String> {
        parse(args.iter().map(|arg| (*arg).to_string()))
    }

    #[test]
    fn parses_output_before_or_after_capture_mode() {
        for args in [
            vec!["babry", "--output", "DP-1", "--screen"],
            vec!["babry", "--screen", "--output", "DP-1"],
        ] {
            assert_eq!(
                parse_args(&args),
                Ok(Command::OnOutput {
                    command: Box::new(Command::Screen),
                    name: "DP-1".into()
                })
            );
        }
        assert!(parse_args(&["babry", "--output"]).is_err());
        assert!(parse_args(&["babry", "--output", "DP-1", "--output", "DP-2"]).is_err());
        assert!(parse_args(&["babry", "--list-outputs", "--output", "DP-1"]).is_err());
    }

    #[test]
    fn gui_flags_do_not_change_existing_shortcuts() {
        assert_eq!(parse_args(&["babry", "--gui"]), Ok(Command::Gui));
        assert_eq!(parse_args(&["babry", "--settings"]), Ok(Command::Settings));
        assert_eq!(parse_args(&["babry", "--setting"]), Ok(Command::Settings));
        for flag in ["--standalone", "--screen", "--gui"] {
            assert!(parse_args(&["babry", "--settings", flag]).is_err());
        }
    }

    #[test]
    fn defaults_to_region_capture() {
        assert_eq!(parse_args(&["babry"]), Ok(Command::Region));
    }

    #[test]
    fn parses_smart_capture_aliases() {
        assert_eq!(parse_args(&["babry", "--smart"]), Ok(Command::Region));
        assert_eq!(parse_args(&["babry", "--window"]), Ok(Command::Region));
    }

    #[test]
    fn rejects_removed_longshot_commands() {
        assert!(parse_args(&["babry", "--longshot"]).is_err());
        assert!(parse_args(&["babry", "--stitch", "out.png", "frame.png"]).is_err());
    }

    #[test]
    fn parses_selection_diagnostics_and_requires_both_paths() {
        assert_eq!(
            parse_args(&["babry", "--debug-selection", "image.png", "debug"]),
            Ok(Command::DebugSelection {
                source: "image.png".into(),
                directory: "debug".into()
            })
        );
        assert!(parse_args(&["babry", "--debug-selection", "image.png"]).is_err());
        assert!(parse_args(&["babry", "--debug-selection"]).is_err());
        assert!(
            parse_args(&["babry", "--debug-selection", "image.png", "debug", "extra"]).is_err()
        );
    }

    #[test]
    fn parses_daemon_commands_and_standalone_with_output() {
        assert_eq!(parse_args(&["babry", "--daemon"]), Ok(Command::Daemon));
        assert_eq!(
            parse_args(&["babry", "--daemon-status"]),
            Ok(Command::DaemonStatus)
        );
        assert_eq!(
            parse_args(&["babry", "--stop-daemon"]),
            Ok(Command::StopDaemon)
        );
        assert_eq!(
            parse_args(&["babry", "--standalone", "--screen", "--output", "DP-2"]),
            Ok(Command::Standalone(Box::new(Command::OnOutput {
                command: Box::new(Command::Screen),
                name: "DP-2".into()
            })))
        );
        for args in [
            ["babry", "--daemon", "--screen"],
            ["babry", "--standalone", "--daemon"],
            ["babry", "--standalone", "--standalone"],
        ] {
            assert!(parse_args(&args).is_err());
        }
    }

    #[test]
    fn save_directory_combines_with_capture_flags_in_any_order() {
        for args in [
            vec![
                "babry",
                "--save-dir",
                "/tmp/截图 目录",
                "--screen",
                "--standalone",
                "--output",
                "DP-2",
            ],
            vec![
                "babry",
                "--output",
                "DP-2",
                "--standalone",
                "--screen",
                "--save-dir",
                "/tmp/截图 目录",
            ],
        ] {
            assert_eq!(
                parse_args(&args),
                Ok(Command::WithSaveDir {
                    directory: "/tmp/截图 目录".into(),
                    command: Box::new(Command::Standalone(Box::new(Command::OnOutput {
                        command: Box::new(Command::Screen),
                        name: "DP-2".into()
                    }))),
                })
            );
        }
        for args in [
            vec!["babry", "--save-dir"],
            vec!["babry", "--save-dir", "--screen"],
            vec!["babry", "--save-dir", ""],
            vec!["babry", "--save-dir", "/tmp/a", "--save-dir", "/tmp/b"],
            vec!["babry", "--save-dir", "/tmp/a", "--daemon"],
            vec!["babry", "--save-dir", "/tmp/a", "--pin", "image.png"],
        ] {
            assert!(parse_args(&args).is_err(), "accepted {args:?}");
        }
    }

    #[test]
    fn parses_pin_surface_command() {
        assert_eq!(
            parse_args(&["babry", "--pin-surface", "image.png"]),
            Ok(Command::PinSurface(PathBuf::from("image.png")))
        );
    }

    #[test]
    fn parses_pin_clipboard_and_edit_commands() {
        assert_eq!(
            parse_args(&["babry", "--pin-clipboard"]),
            Ok(Command::PinClipboard)
        );
        assert_eq!(
            parse_args(&["babry", "--output", "DP-1", "--pin-clipboard"]),
            Ok(Command::OnOutput {
                command: Box::new(Command::PinClipboard),
                name: "DP-1".into(),
            })
        );
        assert_eq!(
            parse_args(&["babry", "--edit", "shot.png"]),
            Ok(Command::Edit(PathBuf::from("shot.png")))
        );
        assert_eq!(
            parse_args(&[
                "babry",
                "--save-dir",
                "/tmp/out",
                "--output",
                "HDMI-A-1",
                "--edit",
                "shot.png"
            ]),
            Ok(Command::WithSaveDir {
                directory: "/tmp/out".into(),
                command: Box::new(Command::OnOutput {
                    command: Box::new(Command::Edit(PathBuf::from("shot.png"))),
                    name: "HDMI-A-1".into(),
                }),
            })
        );
        assert!(parse_args(&["babry", "--edit"]).is_err());
        assert!(parse_args(&["babry", "--pin-clipboard", "extra"]).is_err());
        assert_eq!(
            parse_args(&["babry", "--install-desktop"]),
            Ok(Command::InstallDesktop)
        );
    }
}
