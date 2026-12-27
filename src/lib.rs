//! Babry 核心库入口，按职责划分为 `core/`、`platform/`、`features/`、`ipc/` 与 `ui_host/`。
//!
//! 下方显式区分：
//! - **外部公开接口**：供 `ui/console`、主题插件、原生二进制及集成测试使用；
//! - **库内实现模块**：仅供 `babry` 内部协作，不承诺对外稳定。

pub mod config;
pub mod core;

// --- 核心数据结构与图像内存 ---
#[path = "core/pixels.rs"]
mod pixels;
#[path = "core/shm_image.rs"]
pub mod shm_image;

// --- 桌面协议与平台后端（Wayland / X11 / 剪贴板 / 托盘 / 桌面入口） ---
#[path = "platform/clipboard.rs"]
pub mod clipboard;
#[path = "platform/compositor.rs"]
pub mod compositor;
#[path = "platform/desktop.rs"]
pub mod desktop;
#[path = "platform/kde.rs"]
pub mod kde;
#[path = "platform/native_pin.rs"]
pub mod native_pin;
#[path = "platform/screencopy.rs"]
pub mod screencopy;
#[path = "platform/tray.rs"]
pub mod tray;
#[path = "platform/x11.rs"]
pub mod x11;

// --- 核心功能实现（选区 / 标注 / 导出 / 长图 / OCR / 编辑器状态机） ---
#[path = "features/clip_pin.rs"]
pub mod clip_pin;
#[path = "features/editor_core.rs"]
pub mod editor_core;
#[path = "features/export.rs"]
pub mod export;
#[path = "features/font.rs"]
pub mod font;
#[path = "features/marks.rs"]
pub mod marks;
#[path = "features/ocr.rs"]
pub mod ocr;
#[path = "features/ocr_text.rs"]
mod ocr_text;
#[path = "features/ocr_worker.rs"]
pub mod ocr_worker;
#[path = "features/translate.rs"]
pub mod translate;
#[path = "features/translate_worker.rs"]
pub mod translate_worker;
#[path = "features/smart_select.rs"]
pub mod smart_select;
#[path = "features/stitch.rs"]
pub mod stitch;

// --- 进程通信与命令行 ---
#[path = "ipc/cli.rs"]
pub mod cli;
#[path = "ipc/daemon.rs"]
pub mod daemon;
#[path = "ipc/nudge.rs"]
pub mod nudge;
#[path = "ipc/presentation.rs"]
pub mod presentation;

// --- UI 宿主桥接层（C-ABI HUD 插件加载、主题发现、软件渲染） ---
#[path = "ui_host/hud.rs"]
pub mod hud;
#[path = "ui_host/native_ui.rs"]
pub mod native_ui;
#[path = "ui_host/soft_render.rs"]
pub mod soft_render;
#[path = "ui_host/theme.rs"]
pub mod theme;
