//! 合成器检测、直接 IPC 和 Wayland 输出元数据。
use crate::{
    config::{self, NiriBorderWidth, NiriConfig},
    core::RectPx,
};
use serde_json::Value;
use smithay_client_toolkit::reexports::client::{
    Connection, EventQueue, QueueHandle,
    globals::{GlobalList, registry_queue_init},
    protocol::wl_output::{Transform, WlOutput},
};
use smithay_client_toolkit::{
    delegate_output, delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
};
use std::{
    collections::HashSet,
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Niri,
    Hyprland,
    Kde,
}
impl Backend {
    pub fn detect() -> Result<Self, String> {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .to_lowercase();
        if desktop.contains("kde") || desktop.contains("plasma") {
            return Ok(Self::Kde);
        }
        if desktop.contains("niri") {
            return Ok(Self::Niri);
        }
        if desktop.contains("hypr") {
            return Ok(Self::Hyprland);
        }
        if std::env::var_os("NIRI_SOCKET").is_some() {
            Ok(Self::Niri)
        } else if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
            Ok(Self::Hyprland)
        } else if std::env::var_os("KDE_FULL_SESSION").is_some() {
            Ok(Self::Kde)
        } else {
            Err("当前支持 niri、Hyprland 和 KDE Plasma 6.8+".into())
        }
    }
}
#[derive(Clone, Debug)]
pub struct OutputInfo {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub focused: bool,
}
pub fn select_output(outputs: &[OutputInfo], name: Option<&str>) -> Result<OutputInfo, String> {
    if let Some(name) = name {
        outputs
            .iter()
            .find(|o| o.name == name)
            .cloned()
            .ok_or_else(|| format!("显示器 {name} 不存在或未启用"))
    } else {
        outputs
            .iter()
            .find(|o| o.focused)
            .or_else(|| outputs.first())
            .cloned()
            .ok_or("没有启用的显示器".into())
    }
}
fn niri_query(request: &str) -> Result<Value, String> {
    let path = std::env::var_os("NIRI_SOCKET").ok_or("NIRI_SOCKET 未设置")?;
    let mut socket = UnixStream::connect(path).map_err(|e| format!("连接 niri IPC 失败: {e}"))?;
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .map_err(|e| e.to_string())?;
    writeln!(socket, "\"{request}\"").map_err(|e| e.to_string())?;
    let mut data = String::new();
    BufReader::new(socket)
        .take(4 * 1024 * 1024)
        .read_line(&mut data)
        .map_err(|e| e.to_string())?;
    let mut value: Value = serde_json::from_str(&data).map_err(|e| e.to_string())?;
    match value.get_mut("Ok") {
        Some(payload) => Ok(payload.take()),
        None => Err(format!("niri IPC 返回错误: {value}")),
    }
}
fn hypr_query(request: &str) -> Result<Value, String> {
    use std::io::Read;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR 未设置")?;
    let signature = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").ok_or("Hyprland 实例未设置")?;
    let path = PathBuf::from(runtime)
        .join("hypr")
        .join(signature)
        .join(".socket.sock");
    let mut socket =
        UnixStream::connect(path).map_err(|e| format!("连接 Hyprland IPC 失败: {e}"))?;
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .map_err(|e| e.to_string())?;
    socket
        .write_all(format!("j/{request}").as_bytes())
        .map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    socket
        .take(4 * 1024 * 1024)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    serde_json::from_slice(&data).map_err(|e| e.to_string())
}
pub fn focused_name() -> Option<String> {
    match Backend::detect().ok()? {
        Backend::Niri => niri_query("FocusedOutput")
            .ok()?
            .get("FocusedOutput")?
            .get("name")?
            .as_str()
            .map(str::to_owned),
        Backend::Hyprland => hypr_query("monitors")
            .ok()?
            .as_array()?
            .iter()
            .find(|o| o["focused"] == true)?
            .get("name")?
            .as_str()
            .map(str::to_owned),
        Backend::Kde => crate::kde::active_output().ok(),
    }
}
struct Probe {
    registry: RegistryState,
    outputs: OutputState,
}
impl OutputHandler for Probe {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}
delegate_output!(Probe);
delegate_registry!(Probe);
impl ProvidesRegistryState for Probe {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}
/// 在当前连接上按名称绑定输出，并持有事件队列直到表面退出。
/// 编辑器和贴图必须使用同一个目标输出，不能依赖合成器的默认输出选择。
pub struct BoundOutput {
    pub output: WlOutput,
    _queue: EventQueue<Probe>,
    _state: Probe,
}

pub fn bind_output(connection: &Connection, name: &str) -> Result<BoundOutput, String> {
    let (globals, queue) = registry_queue_init::<Probe>(connection).map_err(|e| e.to_string())?;
    find_output(&globals, queue, name)
}

/// 使用编辑器已获取的全局列表，不再重新向合成器请求 registry。
pub fn bind_known_output(
    connection: &Connection,
    globals: &GlobalList,
    name: &str,
) -> Result<BoundOutput, String> {
    find_output(globals, connection.new_event_queue(), name)
}

fn find_output(
    globals: &GlobalList,
    mut queue: EventQueue<Probe>,
    name: &str,
) -> Result<BoundOutput, String> {
    let qh = queue.handle();
    let mut state = Probe {
        registry: RegistryState::new(globals),
        outputs: OutputState::new(globals, &qh),
    };
    queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
    queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
    let output = state
        .outputs
        .outputs()
        .find(|output| {
            state
                .outputs
                .info(output)
                .and_then(|info| info.name)
                .as_deref()
                == Some(name)
        })
        .ok_or_else(|| format!("显示器 {name} 不存在或未启用"))?;
    Ok(BoundOutput {
        output,
        _queue: queue,
        _state: state,
    })
}

pub fn outputs() -> Result<Vec<OutputInfo>, String> {
    if crate::clipboard::x11_session() {
        return crate::x11::outputs();
    }
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) = registry_queue_init::<Probe>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let mut state = Probe {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
    };
    queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
    queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
    Ok(wayland_outputs(&state.outputs, focused_name().as_deref()))
}

/// 枚举与截图共用的输出逻辑坐标、旋转和缩放换算。
pub(crate) fn wayland_outputs(outputs: &OutputState, focused: Option<&str>) -> Vec<OutputInfo> {
    outputs
        .outputs()
        .filter_map(|o| {
            let i = outputs.info(&o)?;
            let name = i.name?;
            let (x, y) = i.logical_position?;
            let (w, h) = i.logical_size?;
            if w <= 0 || h <= 0 {
                return None;
            }
            let scale = i
                .modes
                .iter()
                .find(|m| m.current)
                .map(|m| {
                    let rotated = matches!(
                        i.transform,
                        Transform::_90
                            | Transform::_270
                            | Transform::Flipped90
                            | Transform::Flipped270
                    );
                    let (pw, ph) = if rotated {
                        (m.dimensions.1, m.dimensions.0)
                    } else {
                        m.dimensions
                    };
                    (pw as f32 / w as f32 + ph as f32 / h as f32) * 0.5
                })
                .unwrap_or(i.scale_factor as f32);
            Some(OutputInfo {
                focused: focused == Some(name.as_str()),
                name,
                x,
                y,
                width: w as u32,
                height: h as u32,
                scale,
            })
        })
        .collect()
}
/// niri 26.04 的平铺窗口不返回 `tile_pos_in_workspace_view`（只有浮动窗口和新版
/// niri 才返回），因此必须用列/行索引、tile 尺寸和焦点列居中重建可见几何。
#[derive(Clone, Copy, Debug)]
struct NiriTile {
    column: usize,
    row: usize,
    width: f64,
    height: f64,
    /// 窗口内容相对 tile 的偏移和尺寸，用于浮动/全屏窗口的内部内容区域。
    offset: (f64, f64),
    window: (f64, f64),
    exact: Option<(f64, f64)>,
    floating: bool,
    focused: bool,
}

fn place_niri_tiles(
    tiles: &[NiriTile],
    view: (f64, f64),
    layout: NiriLayoutConfig,
) -> Vec<(f64, f64, f64, f64)> {
    let gap = layout.gaps;
    let mut placed = vec![(0.0, 0.0, 0.0, 0.0); tiles.len()];
    if tiles.is_empty() {
        return placed;
    }
    let mut complete = true;
    for (slot, tile) in placed.iter_mut().zip(tiles) {
        match tile.exact {
            Some((x, y)) => *slot = (x, y, tile.width, tile.height),
            None => complete = false,
        }
    }
    if complete {
        return placed;
    }
    // 浮动窗口有精确位置，只重建没有位置的平铺窗口；锚点必须是平铺焦点窗口。
    let anchor = tiles
        .iter()
        .position(|tile| tile.focused && tile.exact.is_none())
        .or_else(|| tiles.iter().position(|tile| tile.exact.is_none()))
        .unwrap_or(0);
    let mut columns: Vec<(usize, f64)> = Vec::new();
    for tile in tiles.iter().filter(|tile| tile.exact.is_none()) {
        match columns
            .iter_mut()
            .find(|(column, _)| *column == tile.column)
        {
            Some((_, width)) => *width = width.max(tile.width),
            None => columns.push((tile.column, tile.width)),
        }
    }
    columns.sort_by_key(|(column, _)| *column);
    let column_width = |column: usize| {
        columns
            .iter()
            .find(|(c, _)| *c == column)
            .map(|(_, width)| *width)
            .unwrap_or(0.0)
    };
    // 最高的一列通常占满工作区；用它反推顶栏占掉的逻辑像素。
    let span = columns
        .iter()
        .map(|(column, _)| {
            let mut rows: Vec<&NiriTile> = tiles
                .iter()
                .filter(|tile| tile.exact.is_none() && tile.column == *column)
                .collect();
            rows.sort_by_key(|tile| tile.row);
            rows.iter().map(|tile| tile.height).sum::<f64>()
                + gap * rows.len().saturating_sub(1) as f64
        })
        .fold(0.0, f64::max);
    let working = (span + 2.0 * gap).min(view.1);
    let top = view.1 - working;
    let focus_column = tiles[anchor].column;
    let focus_width = column_width(focus_column);
    let focus_index = columns
        .iter()
        .position(|(column, _)| *column == focus_column)
        .unwrap_or(0);
    // 旧版 IPC 没有平铺坐标。所有列都放得下时，默认从左侧间距开始；
    // 显式居中或滚动偏移未知时，再以焦点列为锚点交给图像分析细调。
    let total_width = gap + columns.iter().map(|(_, w)| w + gap).sum::<f64>();
    let centered = layout.center_focused || (columns.len() == 1 && layout.center_single);
    let mut xs = vec![0.0; columns.len()];
    xs[focus_index] = if !centered && total_width <= view.0 + 1.0 {
        gap + columns[..focus_index]
            .iter()
            .map(|(_, w)| w + gap)
            .sum::<f64>()
    } else {
        ((view.0 - focus_width) / 2.0).max(0.0)
    };
    for index in (focus_index + 1)..columns.len() {
        xs[index] = xs[index - 1] + columns[index - 1].1 + gap;
    }
    for index in (0..focus_index).rev() {
        xs[index] = xs[index + 1] - columns[index].1 - gap;
    }
    for (index, tile) in tiles.iter().enumerate() {
        if tile.exact.is_some() {
            continue;
        }
        let column_index = columns
            .iter()
            .position(|(column, _)| *column == tile.column)
            .unwrap_or(0);
        let mut y = top + gap;
        let mut rows: Vec<&NiriTile> = tiles
            .iter()
            .filter(|row| row.exact.is_none() && row.column == tile.column)
            .collect();
        rows.sort_by_key(|row| row.row);
        for row in rows.into_iter().take_while(|row| row.row < tile.row) {
            y += row.height + gap;
        }
        let x = xs[column_index] + (columns[column_index].1 - tile.width) / 2.0;
        placed[index] = (x, y, tile.width, tile.height);
    }
    // 全屏窗口覆盖整个输出，不参与居中估算。
    for (index, tile) in tiles.iter().enumerate() {
        if tile.exact.is_none() && tile.width >= view.0 - 1.0 && tile.height >= view.1 - 1.0 {
            placed[index] = (0.0, 0.0, view.0, view.1);
        }
    }
    placed
}

/// 合成器窗口种子：包含纯窗口内容与可选的含边框矩形，供智能选区联合对齐并在父子层级间切换。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowSeed {
    pub preferred: RectPx,
    pub inner: RectPx,
    /// 相对于 `inner` 向四个方向扩展的物理像素 `[left, top, right, bottom]`。
    pub outer_pad: [u32; 4],
    pub prefer_outer: bool,
    /// 合成器给了精确位置时，不允许图像对齐将其移到另一个相似窗口。
    pub exact_position: bool,
    /// 浮窗按从前到后的顺序传给检测器，独立于平铺窗口的几何重建。
    pub floating: bool,
}

impl WindowSeed {
    pub const fn plain(rect: RectPx) -> Self {
        Self {
            preferred: rect,
            inner: rect,
            outer_pad: [0; 4],
            prefer_outer: false,
            exact_position: false,
            floating: false,
        }
    }

    pub fn outer_for(inner: RectPx, outer_pad: [u32; 4], bounds: RectPx) -> RectPx {
        let [left, top, right, bottom] = outer_pad;
        RectPx::new(
            inner.x.saturating_sub(left as i32),
            inner.y.saturating_sub(top as i32),
            inner.width.saturating_add(left).saturating_add(right),
            inner.height.saturating_add(top).saturating_add(bottom),
        )
        .clamp_to(bounds)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct NiriLayoutConfig {
    gaps: f64,
    center_focused: bool,
    center_single: bool,
    focus_ring_on: bool,
    focus_ring_width: f64,
    border_on: bool,
    border_width: f64,
}

impl Default for NiriLayoutConfig {
    fn default() -> Self {
        Self {
            gaps: 16.0,
            center_focused: false,
            center_single: false,
            focus_ring_on: true,
            focus_ring_width: 4.0,
            border_on: false,
            border_width: 4.0,
        }
    }
}

fn resolve_niri_layout() -> NiriLayoutConfig {
    let mut layout = NiriLayoutConfig::default();
    if let Some(path) = niri_config_path() {
        let mut visited = HashSet::new();
        load_niri_kdl_file(&path, &mut layout, &mut visited, 0);
    }
    layout
}

fn niri_config_path() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("NIRI_CONFIG").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(explicit));
    }
    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let user_config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| home.map(|home| home.join(".config")))
        .map(|base| base.join("niri/config.kdl"));
    if user_config.as_ref().is_some_and(|path| path.is_file()) {
        return user_config;
    }
    let system = PathBuf::from("/etc/niri/config.kdl");
    system.is_file().then_some(system).or(user_config)
}

fn load_niri_kdl_file(
    path: &Path,
    layout: &mut NiriLayoutConfig,
    visited: &mut HashSet<PathBuf>,
    depth: usize,
) {
    if depth >= 16 {
        return;
    }
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canonical) {
        return;
    }
    let Ok(content) = fs::read_to_string(path) else {
        return;
    };
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    parse_niri_kdl(&content, base_dir, layout, visited, depth);
}

#[derive(Clone, Debug, PartialEq)]
enum KdlToken {
    Word(String),
    Str(String),
    Slashdash,
    LBrace,
    RBrace,
    Sep,
}

fn tokenize_kdl(input: &str) -> Vec<KdlToken> {
    let bytes = input.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\r' => i += 1,
            b'\n' => {
                tokens.push(KdlToken::Sep);
                i += 1;
            }
            b';' => {
                tokens.push(KdlToken::Sep);
                i += 1;
            }
            b'{' => {
                tokens.push(KdlToken::LBrace);
                i += 1;
            }
            b'}' => {
                tokens.push(KdlToken::RBrace);
                i += 1;
            }
            b'\\' => {
                // 行尾反斜杠续行：跳过直到换行符。
                i += 1;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                i += 2;
                let mut depth = 1usize;
                while i + 1 < bytes.len() && depth > 0 {
                    if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                if depth > 0 {
                    break;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'-' => {
                tokens.push(KdlToken::Slashdash);
                i += 2;
            }
            b'"' => {
                i += 1;
                let mut text = String::new();
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 1;
                        let ch = match bytes[i] {
                            b'n' => '\n',
                            b'r' => '\r',
                            b't' => '\t',
                            b'\\' => '\\',
                            b'"' => '"',
                            b'/' => '/',
                            other => other as char,
                        };
                        text.push(ch);
                        i += 1;
                    } else {
                        let ch = input[i..].chars().next().unwrap_or('\0');
                        text.push(ch);
                        i += ch.len_utf8();
                    }
                }
                if i < bytes.len() && bytes[i] == b'"' {
                    i += 1;
                }
                tokens.push(KdlToken::Str(text));
            }
            b'r' | b'#' => {
                if let Some((raw, next)) = parse_kdl_raw_string(input, i) {
                    tokens.push(KdlToken::Str(raw));
                    i = next;
                } else {
                    let start = i;
                    i = scan_kdl_word(input, i);
                    tokens.push(KdlToken::Word(input[start..i].to_string()));
                }
            }
            _ => {
                let start = i;
                i = scan_kdl_word(input, i);
                if i > start {
                    tokens.push(KdlToken::Word(input[start..i].to_string()));
                } else {
                    i += 1;
                }
            }
        }
    }
    tokens
}

fn parse_kdl_raw_string(input: &str, start: usize) -> Option<(String, usize)> {
    let bytes = input.as_bytes();
    let mut i = start;
    if bytes.get(i) == Some(&b'r') {
        i += 1;
    }
    let mut hashes = 0usize;
    while bytes.get(i) == Some(&b'#') {
        hashes += 1;
        i += 1;
    }
    if hashes == 0 || bytes.get(i) != Some(&b'"') {
        return None;
    }
    i += 1;
    let body_start = i;
    while i < bytes.len() {
        if bytes[i] == b'"' && bytes[i + 1..].starts_with(&vec![b'#'; hashes]) {
            return Some((input[body_start..i].to_string(), i + 1 + hashes));
        }
        i += 1;
    }
    None
}

fn scan_kdl_word(input: &str, mut i: usize) -> usize {
    let bytes = input.as_bytes();
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\r' | b'\n' | b';' | b'{' | b'}' | b'"' | b'\\' => break,
            b'/' if i + 1 < bytes.len() && matches!(bytes[i + 1], b'/' | b'*' | b'-') => break,
            _ => {
                let ch = input[i..].chars().next().unwrap_or('\0');
                i += ch.len_utf8();
            }
        }
    }
    i
}

#[derive(Debug)]
struct KdlNode {
    name: String,
    args: Vec<String>,
    children: Vec<KdlNode>,
}

fn parse_kdl_nodes(tokens: &[KdlToken], pos: &mut usize, stop_on_rbrace: bool) -> Vec<KdlNode> {
    let mut nodes = Vec::new();
    while *pos < tokens.len() {
        match &tokens[*pos] {
            KdlToken::Sep => {
                *pos += 1;
            }
            KdlToken::RBrace => {
                if stop_on_rbrace {
                    *pos += 1;
                } else {
                    *pos += 1;
                    continue;
                }
                break;
            }
            KdlToken::Slashdash => {
                *pos += 1;
                // slashdash 跳过紧随的整条节点（含子节点块）。
                while *pos < tokens.len() && matches!(tokens[*pos], KdlToken::Sep) {
                    *pos += 1;
                }
                let _ = parse_single_kdl_node(tokens, pos);
            }
            KdlToken::LBrace => {
                *pos += 1;
                let _ = parse_kdl_nodes(tokens, pos, true);
            }
            KdlToken::Word(_) | KdlToken::Str(_) => {
                if let Some(node) = parse_single_kdl_node(tokens, pos) {
                    nodes.push(node);
                }
            }
        }
    }
    nodes
}

fn parse_single_kdl_node(tokens: &[KdlToken], pos: &mut usize) -> Option<KdlNode> {
    let name = match tokens.get(*pos)? {
        KdlToken::Word(word) | KdlToken::Str(word) => {
            *pos += 1;
            word.clone()
        }
        _ => return None,
    };
    let mut args = Vec::new();
    let mut children = Vec::new();
    while *pos < tokens.len() {
        match &tokens[*pos] {
            KdlToken::Sep => {
                *pos += 1;
                break;
            }
            KdlToken::RBrace => break,
            KdlToken::LBrace => {
                *pos += 1;
                children = parse_kdl_nodes(tokens, pos, true);
                break;
            }
            KdlToken::Slashdash => {
                *pos += 1;
                match tokens.get(*pos) {
                    Some(KdlToken::LBrace) => {
                        *pos += 1;
                        let _ = parse_kdl_nodes(tokens, pos, true);
                    }
                    Some(KdlToken::Word(_) | KdlToken::Str(_)) => {
                        *pos += 1;
                    }
                    _ => {}
                }
            }
            KdlToken::Word(value) | KdlToken::Str(value) => {
                args.push(value.clone());
                *pos += 1;
            }
        }
    }
    Some(KdlNode {
        name,
        args,
        children,
    })
}

fn parse_kdl_f64(value: &str) -> Option<f64> {
    value
        .strip_prefix("width=")
        .unwrap_or(value)
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite() && *number >= 0.0)
}

fn resolve_include_path(base_dir: &Path, raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty())
    {
        return PathBuf::from(home).join(rest);
    }
    let candidate = PathBuf::from(raw);
    if candidate.is_absolute() {
        candidate
    } else {
        base_dir.join(candidate)
    }
}

fn parse_niri_kdl(
    content: &str,
    base_dir: &Path,
    layout: &mut NiriLayoutConfig,
    visited: &mut HashSet<PathBuf>,
    depth: usize,
) {
    let tokens = tokenize_kdl(content);
    let mut pos = 0;
    for node in parse_kdl_nodes(&tokens, &mut pos, false) {
        match node.name.as_str() {
            "include" => {
                if let Some(target) = node.args.first() {
                    let next = resolve_include_path(base_dir, target);
                    load_niri_kdl_file(&next, layout, visited, depth + 1);
                }
            }
            "layout" => apply_niri_layout_nodes(&node.children, layout),
            _ => {}
        }
    }
}

fn apply_niri_layout_nodes(nodes: &[KdlNode], layout: &mut NiriLayoutConfig) {
    for node in nodes {
        match node.name.as_str() {
            "center-focused-column" => {
                layout.center_focused = node.args.first().is_some_and(|s| s == "always");
            }
            "always-center-single-column" => layout.center_single = true,
            "gaps" => {
                if let Some(gaps) = node.args.first().and_then(|value| parse_kdl_f64(value)) {
                    layout.gaps = gaps;
                }
            }
            "focus-ring" => {
                for child in &node.children {
                    match child.name.as_str() {
                        "off" => layout.focus_ring_on = false,
                        "on" => layout.focus_ring_on = true,
                        "width" => {
                            if let Some(width) =
                                child.args.first().and_then(|value| parse_kdl_f64(value))
                            {
                                layout.focus_ring_width = width;
                            }
                        }
                        _ => {}
                    }
                }
            }
            "border" => {
                for child in &node.children {
                    match child.name.as_str() {
                        "off" => layout.border_on = false,
                        "on" => layout.border_on = true,
                        "width" => {
                            if let Some(width) =
                                child.args.first().and_then(|value| parse_kdl_f64(value))
                            {
                                layout.border_width = width;
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn resolve_niri_external_ring(config: &NiriConfig, layout: &NiriLayoutConfig) -> f64 {
    match config.border_width {
        NiriBorderWidth::Auto => {
            if layout.focus_ring_on {
                layout.focus_ring_width.max(0.0)
            } else {
                0.0
            }
        }
        NiriBorderWidth::LogicalPx(width) => width.max(0.0),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_niri_seed(
    tile: &NiriTile,
    placed: (f64, f64, f64, f64),
    view: (f64, f64),
    scale: (f64, f64),
    bounds: RectPx,
    external_ring_logical: f64,
    include_border: bool,
) -> Option<WindowSeed> {
    let (x, y, w, h) = placed;
    let (sx, sy) = scale;
    let (ox, oy) = tile.offset;
    let (ww, wh) = tile.window;
    let valid_inner = ox >= -0.5 && oy >= -0.5 && ox + ww <= w + 1.0 && oy + wh <= h + 1.0;
    let has_internal = valid_inner && (ox > 0.5 || oy > 0.5 || (w - ww) > 0.5 || (h - wh) > 0.5);
    let (ix_l, iy_l, iw_l, ih_l) = if has_internal {
        (x + ox, y + oy, ww, wh)
    } else {
        (x, y, w, h)
    };
    let fullscreen = x <= 1.0 && y <= 1.0 && w >= view.0 - 1.0 && h >= view.1 - 1.0;
    let ring = if !fullscreen && tile.focused {
        external_ring_logical.max(0.0)
    } else {
        0.0
    };
    let (ox_l, oy_l, ow_l, oh_l) = (x - ring, y - ring, w + 2.0 * ring, h + 2.0 * ring);

    let to_edges = |lx: f64, ly: f64, lw: f64, lh: f64| -> (i32, i32, i32, i32) {
        let left = (lx * sx).round() as i32;
        let top = (ly * sy).round() as i32;
        // 旧版 niri 的居中位置是估值，可能刚好落在半像素上。误差不能
        // 传给已知的物理宽高，否则 1673px 的窗口会被扩成 1674px。
        if tile.exact.is_none() {
            return (
                left,
                top,
                left + (lw * sx).round() as i32,
                top + (lh * sy).round() as i32,
            );
        }
        // 精确坐标下，共用一条逻辑边的窗口必须得到同一个物理像素坐标。
        let right = ((lx + lw) * sx).round() as i32;
        let bottom = ((ly + lh) * sy).round() as i32;
        (left, top, right, bottom)
    };
    let (il, it, ir, ib) = to_edges(ix_l, iy_l, iw_l, ih_l);
    let (ol, ot, or, ob) = to_edges(ox_l, oy_l, ow_l, oh_l);

    let inner =
        RectPx::new(il, it, (ir - il).max(0) as u32, (ib - it).max(0) as u32).clamp_to(bounds);
    if inner.width <= 2 || inner.height <= 2 {
        return None;
    }
    let outer_pad = [
        if il < bounds.x {
            0
        } else {
            (il - ol).max(0) as u32
        },
        if it < bounds.y {
            0
        } else {
            (it - ot).max(0) as u32
        },
        if ir > bounds.right() {
            0
        } else {
            (or - ir).max(0) as u32
        },
        if ib > bounds.bottom() {
            0
        } else {
            (ob - ib).max(0) as u32
        },
    ];
    let outer = WindowSeed::outer_for(inner, outer_pad, bounds);
    let preferred = if include_border && outer != inner {
        outer
    } else {
        inner
    };
    Some(WindowSeed {
        preferred,
        inner,
        outer_pad,
        prefer_outer: include_border,
        exact_position: tile.exact.is_some(),
        floating: tile.floating,
    })
}

/// 只有合成器公布的可见顶层窗口几何可作为锚点，不假设 IPC 提供应用内部控件。
pub fn window_regions(output: &OutputInfo, physical: (u32, u32)) -> Vec<RectPx> {
    window_seeds(output, physical)
        .into_iter()
        .map(|seed| seed.preferred)
        .collect()
}

pub fn window_seeds(output: &OutputInfo, physical: (u32, u32)) -> Vec<WindowSeed> {
    let niri_config = config::resolve_niri_config().unwrap_or_default();
    window_seeds_with_config(output, physical, &niri_config)
}

fn hypr_seeds(
    clients: &[Value],
    monitor: Option<&Value>,
    output: &OutputInfo,
    bounds: RectPx,
) -> Vec<WindowSeed> {
    let active = monitor.and_then(|m| m["activeWorkspace"]["id"].as_i64());
    let special = monitor
        .and_then(|m| m["specialWorkspace"]["id"].as_i64())
        .filter(|id| *id != 0);
    let mut visible: Vec<_> = clients
        .iter()
        .filter(|w| {
            if w["hidden"] == true || w["mapped"] == false {
                return false;
            }
            let workspace = w["workspace"]["id"].as_i64();
            w["pinned"] == true
                || active.is_none()
                || workspace.is_none()
                || workspace == active
                || workspace == special
        })
        .collect();
    visible.sort_by_key(|w| {
        (
            w["focused"] != true,
            w["focusHistoryID"].as_u64().unwrap_or(u64::MAX),
        )
    });
    let sx = f64::from(bounds.width) / f64::from(output.width);
    let sy = f64::from(bounds.height) / f64::from(output.height);
    visible
        .into_iter()
        .filter_map(|w| {
            let x = w["at"][0].as_f64()? - f64::from(output.x);
            let y = w["at"][1].as_f64()? - f64::from(output.y);
            let left = (x * sx).round() as i32;
            let top = (y * sy).round() as i32;
            let right = ((x + w["size"][0].as_f64()?) * sx).round() as i32;
            let bottom = ((y + w["size"][1].as_f64()?) * sy).round() as i32;
            let rect = RectPx::new(
                left,
                top,
                right.saturating_sub(left).max(0) as u32,
                bottom.saturating_sub(top).max(0) as u32,
            )
            .clamp_to(bounds);
            (rect.width > 2 && rect.height > 2).then_some(WindowSeed {
                exact_position: true,
                floating: w["floating"] == true || w["pinned"] == true,
                ..WindowSeed::plain(rect)
            })
        })
        .collect()
}

pub fn window_seeds_with_config(
    output: &OutputInfo,
    physical: (u32, u32),
    niri_config: &NiriConfig,
) -> Vec<WindowSeed> {
    let sx = physical.0 as f64 / f64::from(output.width);
    let sy = physical.1 as f64 / f64::from(output.height);
    let bounds = RectPx::new(0, 0, physical.0, physical.1);
    let mut seeds = Vec::new();
    match Backend::detect() {
        Ok(Backend::Hyprland) => {
            if let Ok(clients) = hypr_query("clients")
                && let Some(list) = clients.as_array()
            {
                let monitors = hypr_query("monitors").unwrap_or_default();
                let monitor = monitors
                    .as_array()
                    .and_then(|all| all.iter().find(|m| m["name"] == output.name));
                seeds = hypr_seeds(list, monitor, output, bounds);
            }
        }
        Ok(Backend::Niri) => {
            let layout_config = resolve_niri_layout();
            let external_ring = resolve_niri_external_ring(niri_config, &layout_config);
            // 只取截图输出上当前活动工作区的窗口，避免其他显示器的坐标混入。
            let workspaces = niri_query("Workspaces").unwrap_or_default();
            let Some(workspace) = workspaces["Workspaces"].as_array().and_then(|list| {
                list.iter()
                    .find(|w| w["output"] == output.name && w["is_active"] == true)
            }) else {
                // IPC 查询失败时只使用当前截图，不能引入其他工作区的隐藏窗口。
                return seeds;
            };
            let Some(id) = workspace["id"].as_u64() else {
                return seeds;
            };
            let mut tiles = Vec::new();
            if let Ok(v) = niri_query("Windows")
                && let Some(list) = v["Windows"].as_array()
            {
                let mut visible: Vec<_> = list
                    .iter()
                    .filter(|w| w["workspace_id"].as_u64() == Some(id))
                    .collect();
                // IPC 不给出完整的 Z 序。多个浮窗按最近焦点时间估计前后顺序。
                visible.sort_by_key(|w| {
                    let time = &w["focus_timestamp"];
                    std::cmp::Reverse((time["secs"].as_u64(), time["nanos"].as_u64()))
                });
                for window in visible {
                    let layout = &window["layout"];
                    let (Some(width), Some(height)) = (
                        layout["tile_size"][0].as_f64(),
                        layout["tile_size"][1].as_f64(),
                    ) else {
                        continue;
                    };
                    if width <= 1.0 || height <= 1.0 {
                        continue;
                    }
                    let index = |value: &Value, fallback: usize| {
                        value
                            .as_array()
                            .and_then(|pair| {
                                Some((
                                    pair.first()?.as_u64()? as usize,
                                    pair.get(1)?.as_u64()? as usize,
                                ))
                            })
                            .unwrap_or((fallback, fallback))
                    };
                    let (column, row) = index(&layout["pos_in_scrolling_layout"], 1);
                    let offset = (
                        layout["window_offset_in_tile"][0].as_f64().unwrap_or(0.0),
                        layout["window_offset_in_tile"][1].as_f64().unwrap_or(0.0),
                    );
                    let window_size = (
                        layout["window_size"][0].as_f64().unwrap_or(width),
                        layout["window_size"][1].as_f64().unwrap_or(height),
                    );
                    let exact = layout["tile_pos_in_workspace_view"][0]
                        .as_f64()
                        .zip(layout["tile_pos_in_workspace_view"][1].as_f64());
                    let floating = window["is_floating"] == true;
                    if floating && exact.is_none() {
                        continue;
                    }
                    tiles.push(NiriTile {
                        column,
                        row,
                        width,
                        height,
                        offset,
                        window: window_size,
                        exact,
                        floating,
                        focused: window["is_focused"] == true
                            || (workspace["active_window_id"].is_u64()
                                && workspace["active_window_id"] == window["id"]),
                    });
                }
            }
            let view = (f64::from(output.width), f64::from(output.height));
            let placed = place_niri_tiles(&tiles, view, layout_config);
            let focused = tiles.iter().position(|tile| tile.focused);
            let order = focused
                .into_iter()
                .chain((0..tiles.len()).filter(|index| Some(*index) != focused));
            for index in order {
                if let Some(seed) = build_niri_seed(
                    &tiles[index],
                    placed[index],
                    view,
                    (sx, sy),
                    bounds,
                    external_ring,
                    niri_config.include_border,
                ) {
                    seeds.push(seed);
                }
            }
        }
        _ => {}
    }
    seeds
}
use std::io::Read;

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(column: usize, width: f64, height: f64, focused: bool) -> NiriTile {
        NiriTile {
            column,
            row: 1,
            width,
            height,
            offset: (0.0, 0.0),
            window: (width, height),
            exact: None,
            floating: false,
            focused,
        }
    }

    #[test]
    fn centered_estimate_preserves_the_reported_physical_size() {
        let focused = tile(2, 1338.4, 1086.4, true);
        let seed = build_niri_seed(
            &focused,
            ((2048. - 1338.4) / 2., 49.6, 1338.4, 1086.4),
            (2048., 1152.),
            (1.25, 1.25),
            RectPx::new(0, 0, 2560, 1440),
            4.,
            true,
        )
        .unwrap();
        assert_eq!((seed.inner.width, seed.inner.height), (1673, 1358));
        assert_eq!(seed.outer_pad, [5; 4]);
    }

    #[test]
    fn exact_fractional_neighbors_share_one_edge() {
        let mut a = tile(1, 101., 80., true);
        a.exact = Some((1., 1.));
        let mut b = tile(2, 100., 80., false);
        b.exact = Some((102., 1.));
        let get = |t: &NiriTile| {
            let (x, y) = t.exact.unwrap();
            build_niri_seed(
                t,
                (x, y, t.width, t.height),
                (400., 240.),
                (1.25, 1.25),
                RectPx::new(0, 0, 500, 300),
                0.,
                false,
            )
            .unwrap()
        };
        assert_eq!(get(&a).inner.right(), get(&b).inner.x);
        assert!(get(&a).exact_position);
    }

    #[test]
    fn hyprland_filters_hidden_workspaces_and_preserves_special_and_pinned_windows() {
        let monitor = serde_json::json!({"activeWorkspace":{"id":2},"specialWorkspace":{"id":-98}});
        let output = OutputInfo {
            name: "DP-1".into(),
            width: 800,
            height: 600,
            x: 800,
            y: 0,
            scale: 1.25,
            focused: true,
        };
        let clients = serde_json::json!([
            {"at":[800,0],"size":[100,80],"workspace":{"id":1}},
            {"at":[800,0],"size":[100,80],"workspace":{"id":2},"hidden":true},
            {"at":[810,0],"size":[100,80],"workspace":{"id":2},"focusHistoryID":2},
            {"at":[900,0],"size":[100,80],"workspace":{"id":-98},"focusHistoryID":0,"floating":true},
            {"at":[980,0],"size":[100,80],"workspace":{"id":1},"pinned":true},
            {"at":[100,0],"size":[100,80],"workspace":{"id":2}}
        ]);
        let seeds = hypr_seeds(
            clients.as_array().unwrap(),
            Some(&monitor),
            &output,
            RectPx::new(0, 0, 1000, 750),
        );
        assert_eq!(seeds.len(), 3);
        assert_eq!(seeds[0].inner.x, 125);
        assert!(seeds[0].floating && seeds[2].floating);
        assert!(seeds.iter().all(|s| s.exact_position));
    }

    #[test]
    fn niri_reconstruction_centers_focused_column_and_keeps_gaps() {
        // 与 niri 26.04 的 2048×1152、scale 1.25、gaps 16、默认 2/3 列宽一致。
        let tiles = vec![
            tile(1, 1338.4, 1086.4, false),
            tile(2, 1338.4, 1086.4, true),
            tile(3, 1338.4, 1086.4, false),
        ];
        let placed = place_niri_tiles(&tiles, (2048.0, 1152.0), NiriLayoutConfig::default());
        let close = |a: f64, b: f64| (a - b).abs() < 0.6;
        assert!(close(placed[1].0, 354.8), "{:?}", placed);
        // 顶栏占 33.6 逻辑像素，上下各留 16。
        assert!(close(placed[1].1, 49.6), "{:?}", placed);
        assert!(close(placed[2].0, 354.8 + 1338.4 + 16.0), "{:?}", placed);
        assert!(close(placed[0].0, 354.8 - 1338.4 - 16.0), "{:?}", placed);
    }

    #[test]
    fn niri_visible_columns_honor_centering_preferences() {
        let cfg = NiriLayoutConfig {
            gaps: 12.0,
            ..Default::default()
        };
        let tiles = [tile(1, 596.0, 776.0, false), tile(2, 596.0, 776.0, true)];
        let view = (1280., 800.);
        let placed = place_niri_tiles(&tiles, view, cfg);
        assert_eq!(placed[0].0, 12.);
        assert_eq!(placed[1].0, 620.);
        assert_eq!(place_niri_tiles(&tiles[..1], view, cfg)[0].0, 12.);
        let single = NiriLayoutConfig {
            center_single: true,
            ..cfg
        };
        assert_eq!(place_niri_tiles(&tiles[..1], view, single)[0].0, 342.);
        assert_eq!(place_niri_tiles(&tiles, view, single)[1].0, 620.);
        let always = NiriLayoutConfig {
            center_focused: true,
            ..cfg
        };
        assert_eq!(place_niri_tiles(&tiles, view, always)[1].0, 342.);
    }

    #[test]
    fn niri_exact_positions_are_used_when_all_are_known() {
        let mut exact = tile(1, 400.0, 300.0, true);
        exact.exact = Some((120.0, 80.0));
        let mut second = tile(2, 400.0, 300.0, false);
        second.exact = Some((536.0, 80.0));
        let placed = place_niri_tiles(
            &[exact, second],
            (1024.0, 768.0),
            NiriLayoutConfig::default(),
        );
        assert_eq!(placed[0], (120.0, 80.0, 400.0, 300.0));
        assert_eq!(placed[1], (536.0, 80.0, 400.0, 300.0));
    }

    #[test]
    fn niri_placement_handles_missing_window_list() {
        assert!(place_niri_tiles(&[], (2048.0, 1152.0), NiriLayoutConfig::default()).is_empty());
    }

    #[test]
    fn niri_stacked_rows_are_placed_below_each_other() {
        let first = tile(1, 400.0, 300.0, true);
        let mut second = tile(1, 400.0, 300.0, false);
        second.row = 2;
        let placed = place_niri_tiles(
            &[first, second],
            (1024.0, 768.0),
            NiriLayoutConfig::default(),
        );
        assert!(
            close_enough(placed[1].1, placed[0].1 + 300.0 + 16.0),
            "{:?}",
            placed
        );
        assert!(close_enough(placed[0].0, placed[1].0));
    }

    fn close_enough(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.6
    }

    #[test]
    fn niri_kdl_parses_includes_comments_slashdash_and_layout_overrides() {
        let root = tempfile::tempdir().unwrap();
        let cfg_dir = root.path().join("cfg");
        fs::create_dir_all(&cfg_dir).unwrap();
        let main_kdl = root.path().join("config.kdl");
        let layout_kdl = cfg_dir.join("layout.kdl");
        let theme_kdl = root.path().join("theme.kdl");

        fs::write(
            &main_kdl,
            r#"
            // 注释不应生效
            /* 外层 /* 嵌套 */ 注释 */
            include "./cfg/layout.kdl"
            /-include "./missing_slashdash.kdl"
            include "./theme.kdl"
            /-layout {
                gaps 99
                focus-ring { off }
            }
            window-rule {
                focus-ring { off }
                border { on; width 12 }
            }
            "#,
        )
        .unwrap();
        fs::write(
            &layout_kdl,
            r#"
            layout {
                gaps 12
                center-focused-column "always"
                always-center-single-column
                focus-ring {
                    width 6
                }
                border {
                    /-on
                    width 2
                }
            }
            "#,
        )
        .unwrap();
        fs::write(
            &theme_kdl,
            r##"
            layout {
                focus-ring { active-color "#f5b8af" }
                border { active-color "#171212" }
            }
            "##,
        )
        .unwrap();

        let mut layout = NiriLayoutConfig::default();
        let mut visited = HashSet::new();
        load_niri_kdl_file(&main_kdl, &mut layout, &mut visited, 0);
        assert_eq!(layout.gaps, 12.0);
        assert!(layout.center_focused && layout.center_single);
        assert!(layout.focus_ring_on);
        assert_eq!(layout.focus_ring_width, 6.0);
        assert!(!layout.border_on);
        assert_eq!(layout.border_width, 2.0);

        fs::write(
            &theme_kdl,
            "layout { focus-ring { off; } border { on; width 3; } }\n",
        )
        .unwrap();
        let mut layout = NiriLayoutConfig::default();
        let mut visited = HashSet::new();
        load_niri_kdl_file(&main_kdl, &mut layout, &mut visited, 0);
        assert!(!layout.focus_ring_on);
        assert!(layout.border_on);
        assert_eq!(layout.border_width, 3.0);
    }

    #[test]
    fn niri_seed_supports_focus_ring_internal_border_and_include_border_toggle() {
        let bounds = RectPx::new(0, 0, 2560, 1440);
        let view = (2048.0, 1152.0);
        let scale = (1.25, 1.25);

        // 1) focus-ring 外扩 4 逻辑像素（1.25x 下每边 5 物理像素）
        let focused = tile(2, 1338.4, 1086.4, true);
        let placed = (354.8, 49.6, 1338.4, 1086.4);
        let with_ring = build_niri_seed(&focused, placed, view, scale, bounds, 4.0, true).unwrap();
        assert_eq!(with_ring.inner, RectPx::new(444, 62, 1673, 1358));
        assert_eq!(with_ring.outer_pad, [5, 5, 5, 5]);
        assert_eq!(with_ring.preferred, RectPx::new(439, 57, 1683, 1368));
        assert!(with_ring.prefer_outer);

        let without_ring =
            build_niri_seed(&focused, placed, view, scale, bounds, 4.0, false).unwrap();
        assert_eq!(without_ring.preferred, RectPx::new(444, 62, 1673, 1358));
        assert_eq!(without_ring.outer_pad, [5, 5, 5, 5]);
        assert!(!without_ring.prefer_outer);

        // 2) 非焦点窗口没有 focus-ring
        let unfocused = tile(3, 1338.4, 1086.4, false);
        let unfocused_seed =
            build_niri_seed(&unfocused, placed, view, scale, bounds, 4.0, true).unwrap();
        assert_eq!(unfocused_seed.outer_pad, [0, 0, 0, 0]);
        assert_eq!(unfocused_seed.preferred, unfocused_seed.inner);

        // 3) 开启 niri border (width 2, focus-ring off)：tile 含边框，window 为纯内容
        let mut bordered = tile(2, 1342.4, 1090.4, true);
        bordered.offset = (2.0, 2.0);
        bordered.window = (1338.4, 1086.4);
        let border_pref = build_niri_seed(
            &bordered,
            (352.8, 47.6, 1342.4, 1090.4),
            view,
            scale,
            bounds,
            0.0,
            true,
        )
        .unwrap();
        assert_eq!(border_pref.inner, RectPx::new(444, 62, 1673, 1358));
        assert_eq!(border_pref.preferred, RectPx::new(441, 60, 1678, 1363));

        let content_pref = build_niri_seed(
            &bordered,
            (352.8, 47.6, 1342.4, 1090.4),
            view,
            scale,
            bounds,
            0.0,
            false,
        )
        .unwrap();
        assert_eq!(content_pref.preferred, RectPx::new(444, 62, 1673, 1358));

        // 4) 全屏窗口不外扩
        let full = tile(1, 2048.0, 1152.0, true);
        let full_seed = build_niri_seed(
            &full,
            (0.0, 0.0, 2048.0, 1152.0),
            view,
            scale,
            bounds,
            4.0,
            true,
        )
        .unwrap();
        assert_eq!(full_seed.outer_pad, [0, 0, 0, 0]);
        assert_eq!(full_seed.preferred, bounds);
    }
}
