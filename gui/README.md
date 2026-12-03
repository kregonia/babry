# Babry 工作台

**`babry --gui`** 打开工作台；**`babry --settings`** 直达设置。原来的 `babry` 命令仍立即截图。工作台是独立的 GPUI 进程，不会让空闲后台加载 Vulkan。

| 页面 | 浅色 | 深色 |
| --- | --- | --- |
| 截图 | [工作台](../docs/images/workbench/home.png) | [工作台](../docs/images/workbench/home-dark.png) |
| 常规设置 | [设置列表](../docs/images/workbench/general.png) | [设置列表](../docs/images/workbench/general-dark.png) |
| 标注工具 | [画笔设置](../docs/images/workbench/tools-light.png) | [10 px 笔迹预览](../docs/images/workbench/saved-settings.png) |

另见 [OCR 设置](../docs/images/workbench/ocr.png) 和 [原生底栏与形状菜单](../docs/images/workbench/toolbar.png)。图片均裁自真实窗口。

## 使用

1. 在常规设置中更改外观、保存位置或 niri 边框。OCR 通过外部命令或 Unix Socket 提供；没有后端时不会显示不可用的识别按钮。
2. 在标注工具页直接点选标签，拖动滑杆，再用左右键微调。实时样张用来比较效果，大笔宽会缩小展示。原生编辑器使用实际配置值。
3. 点击「保存更改」或 `Ctrl+S` 写入 `$XDG_CONFIG_HOME/babry/config.toml`（通常为 `~/.config/babry/config.toml`）。未保存时可撤销；退出保护会避免丢失草稿。
4. 在「截图」页启动区域或全屏截图。工作台会先退出，原生底栏保留拖动把手和独立子菜单；宽屏时快捷色与工具同排，窄屏回到参数行。

## 安装与资源限制

[完整包和源码安装步骤](../README.md#快速开始)。完整包内 `install.sh` 安装桌面入口、启动器和两个 systemd 用户单元。`babry` 启动器默认启用严格预算：`babry-background.slice`（后台与工作台合计 **79,953,920 B**）和 `babry.slice`（全流程合计 **159,973,376 B**），均禁用 swap。单文件 CLI、未安装的 `bin/babry` 和直接构建的二进制默认不施加硬限额。严格入口与非严格入口不共用 daemon，请通过同一入口启动后台、发起截图和查询状态。

在 2560×1440 的隔离 KWin Wayland、X11（rootful Xwayland + Openbox）桌面上，用指针操作设置、保存并重开，进入原生编辑器画线、选择快捷色、导出 PNG。两端均确认导出笔迹为 10 个物理像素、矩形为蓝色，工作台没有被截入。这是常规截图场景，不保证任意大的长图或任意外部 OCR 在硬限额下都能完成。需要复验时可在专用测试桌面运行 `gpui_settings_capture_and_memory`，不要在正在工作的桌面注入输入。
