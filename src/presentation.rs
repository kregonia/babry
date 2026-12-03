//! 同会话的 GPUI 工作台与原生编辑器互斥。后台本身不连显示服务器、不持锁。
//! 不依赖 GPUI；快捷键碰上工作台会先让它退出，再取屏，避免把工作台截进图里。
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    os::unix::{
        fs::OpenOptionsExt,
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

fn session_file() -> Result<(File, PathBuf), String> {
    let directory = crate::daemon::socket_path()?.with_file_name("presentation.lock");
    crate::daemon::private_directory(directory.parent().expect("会话父目录"))?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(&directory)
        .map_err(|e| format!("无法打开界面锁: {e}"))?;
    Ok((lock, directory.with_file_name("gui.sock")))
}

pub const HOME: u8 = b'H';
pub const SETTINGS: u8 = b'S';
pub const YIELD: u8 = b'Y';

/// 独占锁要保持到 GPU 进程退出或 exec（文件描述符 CLOEXEC）。
pub struct PanelLease {
    _lock: File,
    socket: PathBuf,
}
impl Drop for PanelLease {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket);
    }
}

fn request(mut stream: UnixStream, command: u8) -> Result<(), String> {
    let timeout = Some(Duration::from_secs(3));
    let mut reply = [0];
    stream
        .set_read_timeout(timeout)
        .and_then(|()| stream.set_write_timeout(timeout))
        .and_then(|()| stream.write_all(&[command]))
        .and_then(|()| stream.read_exact(&mut reply))
        .map_err(|e| format!("工作台没有响应: {e}"))?;
    match reply[0] {
        b'+' => Ok(()),
        _ => Err("工作台有未保存的设置，请先保存或撤销更改".into()),
    }
}

/// 已经有同会话的工作台则只切页，不重复初始化 Vulkan。
pub fn open_panel(settings: bool) -> Result<Option<(PanelLease, UnixListener)>, String> {
    let (lock, socket) = session_file()?;
    match lock.try_lock() {
        Ok(()) => (),
        Err(TryLockError::WouldBlock) => {
            if let Ok(stream) = UnixStream::connect(&socket) {
                request(stream, if settings { SETTINGS } else { HOME })?;
                return Ok(None);
            }
            return Err("当前正在截图、编辑或启动工作台；请完成后再打开设置".into());
        }
        Err(error) => return Err(error.to_string()),
    }
    match fs::remove_file(&socket) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(format!("无法清理旧工作台端点: {e}")),
    }
    let listener = UnixListener::bind(&socket).map_err(|e| format!("无法监听工作台: {e}"))?;
    Ok(Some((
        PanelLease {
            _lock: lock,
            socket,
        },
        listener,
    )))
}

/// 编辑器持共享锁，保留原有多个独立编辑器的能力。没有 XDG 运行目录时也不能破坏
/// 已有的纯 X11 standalone 用法（此时工作台自身无法启动）。
pub fn editor_lease() -> Result<Option<File>, String> {
    if crate::daemon::socket_path().is_err() {
        return Ok(None);
    }
    let (lock, socket) = session_file()?;
    match lock.try_lock_shared() {
        Ok(()) => return Ok(Some(lock)),
        Err(TryLockError::WouldBlock) => (),
        Err(e) => return Err(e.to_string()),
    }
    request(
        UnixStream::connect(&socket).map_err(|e| format!("连接工作台失败: {e}"))?,
        YIELD,
    )?;
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        match lock.try_lock_shared() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) if Instant::now() < until => {
                thread::sleep(Duration::from_millis(10))
            }
            Err(e) => return Err(format!("工作台尚未退出: {e}")),
        }
    }
    settle();
    Ok(Some(lock))
}

/// 窗口已退出并不表示合成器已结束淡出（KWin 仍可能合成最后一帧）。
/// 只在 GUI → 截图交接时等待，不拖慢没有打开工作台的普通快捷键。
pub fn settle() {
    thread::sleep(Duration::from_millis(400));
}
