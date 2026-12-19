//! 选区微调。数据报只交给当前拥有键盘焦点的编辑器，不通过启动器唤起截图。
use crate::{core::RectPx, daemon};
use std::{
    fs, io,
    os::unix::{fs::MetadataExt, net::UnixDatagram},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Move,
    Expand,
    Shrink,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nudge {
    pub op: Operation,
    pub direction: Direction,
    pub pixels: u16,
}

const OPS: [Operation; 3] = [Operation::Move, Operation::Expand, Operation::Shrink];
const DIRS: [Direction; 4] = [
    Direction::Left,
    Direction::Right,
    Direction::Up,
    Direction::Down,
];
impl Nudge {
    pub fn parse(args: &[String]) -> Result<Self, String> {
        let usage = "用法为 babry --nudge move|expand|shrink left|right|up|down [像素数]";
        let [op, dir, rest @ ..] = args else {
            return Err(usage.into());
        };
        let op = match op.as_str() {
            "move" => Operation::Move,
            "expand" => Operation::Expand,
            "shrink" => Operation::Shrink,
            _ => return Err(usage.into()),
        };
        let direction = match dir.as_str() {
            "left" => Direction::Left,
            "right" => Direction::Right,
            "up" => Direction::Up,
            "down" => Direction::Down,
            _ => return Err(usage.into()),
        };
        let pixels = match rest {
            [] => 1,
            [v] => v
                .parse::<u16>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or("微调像素数必须是 1 到 65535 的整数")?,
            _ => return Err(usage.into()),
        };
        Ok(Self {
            op,
            direction,
            pixels,
        })
    }

    pub fn apply(self, r: RectPx, bounds: RectPx) -> RectPx {
        use Direction::*;
        if r.width == 0 || r.height == 0 || r.clamp_to(bounds) != r {
            return r;
        }
        let step = i32::from(self.pixels);
        if self.op == Operation::Move {
            let (x, y) = match self.direction {
                Left => (-step, 0),
                Right => (step, 0),
                Up => (0, -step),
                Down => (0, step),
            };
            return RectPx {
                x: r.x
                    .saturating_add(x)
                    .clamp(bounds.x, bounds.right() - r.width as i32),
                y: r.y
                    .saturating_add(y)
                    .clamp(bounds.y, bounds.bottom() - r.height as i32),
                ..r
            };
        }
        let d = if self.op == Operation::Shrink {
            -step
        } else {
            step
        };
        let (mut l, mut t, mut right, mut bottom) = (r.x, r.y, r.right(), r.bottom());
        match self.direction {
            Left => l = l.saturating_sub(d).clamp(bounds.x, right - 1),
            Right => right = right.saturating_add(d).clamp(l + 1, bounds.right()),
            Up => t = t.saturating_sub(d).clamp(bounds.y, bottom - 1),
            Down => bottom = bottom.saturating_add(d).clamp(t + 1, bounds.bottom()),
        }
        RectPx::new(l, t, (right - l) as u32, (bottom - t) as u32)
    }
    fn packet(self) -> [u8; 4] {
        let [hi, lo] = self.pixels.to_be_bytes();
        [self.op as u8, self.direction as u8, hi, lo]
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        let &[op, dir, hi, lo] = bytes else {
            return None;
        };
        let pixels = u16::from_be_bytes([hi, lo]);
        if pixels == 0 {
            return None;
        }
        Some(Self {
            op: *OPS.get(op as usize)?,
            direction: *DIRS.get(dir as usize)?,
            pixels,
        })
    }
}

fn endpoint() -> Result<PathBuf, String> {
    let path = daemon::socket_path()?.with_file_name("nudge.sock");
    daemon::private_directory(path.parent().ok_or("会话目录无效")?)?;
    Ok(path)
}
pub fn send(nudge: Nudge) -> Result<(), String> {
    let path = endpoint()?;
    send_to(&path, nudge).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
            "当前没有可微调的截图选区".into()
        }
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "微调响应超时".into(),
        _ => format!("微调失败，{e}"),
    })
}
fn send_to(path: &Path, nudge: Nudge) -> io::Result<()> {
    let reply = tempfile::Builder::new()
        .prefix("r")
        .tempdir_in(path.parent().unwrap())?;
    let socket = UnixDatagram::bind(reply.path().join("s"))?;
    let timeout = Some(Duration::from_millis(500));
    socket.set_read_timeout(timeout)?;
    socket.set_write_timeout(timeout)?;
    socket.connect(path)?;
    socket.send(&nudge.packet())?;
    let mut ack = [0; 1];
    match socket.recv(&mut ack)? {
        1 if ack == [1] => Ok(()),
        _ => Err(io::Error::other("当前操作不允许调整选区")),
    }
}

pub struct Receiver {
    pub socket: UnixDatagram,
    path: PathBuf,
    ino: u64,
}
impl Receiver {
    pub fn active() -> Option<Self> {
        let path = endpoint().ok()?;
        Self::bind(path)
            .map_err(|e| eprintln!("babry: 无法启用微调，{e}"))
            .ok()
    }
    fn bind(path: PathBuf) -> io::Result<Self> {
        // 先绑定再原子替换，恢复焦点或上次异常退出都不留下空档。
        let tmp = tempfile::Builder::new()
            .prefix("n")
            .tempdir_in(path.parent().unwrap())?;
        let addr = tmp.path().join("s");
        let socket = UnixDatagram::bind(&addr)?;
        socket.set_nonblocking(true)?;
        let ino = fs::symlink_metadata(&addr)?.ino();
        fs::rename(addr, &path)?;
        Ok(Self { socket, path, ino })
    }
    pub fn drain(&self, mut apply: impl FnMut(Nudge) -> bool) {
        // 多读一字节拒绝被截断的长数据报。每轮限量，避免按键长按饿死渲染。
        let mut bytes = [0; 5];
        for _ in 0..32 {
            let Ok((n, peer)) = self.socket.recv_from(&mut bytes) else {
                break;
            };
            let ok = Nudge::decode(&bytes[..n]).is_some_and(&mut apply);
            let _ = self.socket.send_to_addr(&[u8::from(ok)], &peer);
        }
    }
}
impl Drop for Receiver {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.path).is_ok_and(|m| m.ino() == self.ino) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Command, parse};
    #[test]
    fn nudge_parse_and_clamp() {
        let cli = |s: &str| parse(s.split_whitespace().map(str::to_owned));
        let Command::Nudge(step) = cli("babry --nudge move left").unwrap() else {
            panic!()
        };
        let b = RectPx::new(0, 0, 100, 90);
        let r = RectPx::new(5, 5, 70, 50);
        assert_eq!(step.apply(r, b).x, 4);
        for (args, expected) in [
            ("expand right 200", RectPx::new(5, 5, 95, 50)),
            ("shrink up 70", RectPx::new(5, 54, 70, 1)),
            ("move down 65535", RectPx::new(5, 40, 70, 50)),
        ] {
            let Command::Nudge(n) = cli(&format!("babry --nudge {args}")).unwrap() else {
                panic!()
            };
            assert_eq!(Nudge::decode(&n.packet()), Some(n));
            assert_eq!(n.apply(r, b), expected);
        }
        for args in [
            "",
            "move",
            "left left",
            "move top",
            "expand up 0",
            "move up -1",
            "shrink down 65536",
            "move left 1 2",
            "move up --screen",
            "move down --standalone",
            "move left --output DP-2",
        ] {
            assert!(cli(&format!("babry --nudge {args}")).is_err());
        }
    }
    #[test]
    fn only_latest_editor_receives_adjustments() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("nudge.sock");
        let n = Nudge {
            op: Operation::Expand,
            direction: Direction::Right,
            pixels: 10,
        };
        assert!(send_to(&path, n).is_err());
        let old = Receiver::bind(path.clone()).unwrap();
        let active = Receiver::bind(path.clone()).unwrap();
        drop(old);
        for accepted in [true, false] {
            std::thread::scope(|scope| {
                let request = scope.spawn(|| send_to(&path, n));
                while !request.is_finished() {
                    active.drain(|value| {
                        assert_eq!(value, n);
                        accepted
                    });
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert_eq!(request.join().unwrap().is_ok(), accepted);
            });
        }
        drop(active);
        assert!(!path.exists());
    }
}
