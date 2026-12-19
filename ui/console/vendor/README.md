# 工作台依赖补丁

`gpui/` 来自 crates.io `gpui 0.2.2`（crate SHA-256 `979b45cfa6ec723b6f42330915a1b3769b930d02b2d505f9697f8ca602bee707`，Apache-2.0）。保留上游布局、交互、字体及 SVG，不依赖用户修改 Cargo 缓存。

本地补丁仅替换 Linux 平台的呈现端：`platform/linux/software.rs` 将工作台需要的场景图元光栅化；Wayland 使用两个有界的 `wl_shm` 槽，等到 `release` 后复用，X11 以有界条带调用 PutImage。不启用 Blade/Vulkan，不再需要原来的 `gpu-alloc` 补丁。大窗口只在 Wayland 超出像素预算时降低绘制分辨率，保持逻辑布局与命中坐标不变。没有实现 GPUI 的通用视频表面等工作台未使用的功能。

更新 GPUI 时需复测：硬限额启动、niri 分数缩放下的点击与保存、X11 及 KWin、从工作台进入原生编辑器后导出像素。