# Babry 工作台

**`babry --gui`** 打开工作台；**`babry --settings`** 直达设置。原来的 `babry` 命令仍立即截图。工作台保留独立的 GPUI 进程，使用软件绘制：Wayland 经 `wl_shm` 提交，X11 分条上传，不初始化 Vulkan。原生编辑器与后台不加载 GPUI。

| 页面 | 浅色 | 深色 |
| --- | --- | --- |
| 截图 | [工作台](../docs/images/workbench/home.png) | [工作台](../docs/images/workbench/home-dark.png) |
| 常规设置 | [设置列表](../docs/images/workbench/general.png) | [设置列表](../docs/images/workbench/general-dark.png) |
| 标注工具 | [画笔设置](../docs/images/workbench/tools-light.png) | [标注工具（深色）](../docs/images/workbench/saved-settings.png) |

另见 [OCR 设置](../docs/images/workbench/ocr.png)、[原生底栏（深色）](../docs/images/workbench/toolbar.png) 与 [原生底栏（浅色）](../docs/images/workbench/toolbar-light.png)。图片均截自真实窗口与原生渲染管线。

## 使用

1. 在常规设置中更改外观（跟随系统 / 浅色 / 深色）、保存位置或 niri 边框。主题与原生截图编辑工具栏同步生效；OCR 通过外部命令或 Unix Socket 提供，没有后端时不会显示不可用的识别按钮。
2. 在标注工具页直接点选标签，拖动滑杆，再用左右键微调。实时样张用来比较效果，大笔宽会缩小展示。原生编辑器使用实际配置值。
3. 点击「保存更改」或 `Ctrl+S` 写入 `$XDG_CONFIG_HOME/babry/config.toml`（通常为 `~/.config/babry/config.toml`）。未保存时可撤销；退出保护会避免丢失草稿。
4. 在「截图」页启动区域或全屏截图。工作台会先退出，原生底栏保留拖动把手和独立子菜单；宽屏时快捷色与工具同排，窄屏回到参数行。

## 安装与资源限制

[完整包和源码安装步骤](../README.md#快速开始)。完整包内 `install.sh` 安装桌面入口、启动器和两个 systemd 用户单元。`babry` 启动器默认启用严格预算：`babry-background.slice`（后台与工作台合计 **79,953,920 B**）和 `babry.slice`（全流程合计 **159,973,376 B**），均禁用 swap。单文件 CLI、未安装的 `bin/babry` 和直接构建的二进制默认不施加硬限额。严格入口与非严格入口不共用 daemon，请通过同一入口启动后台、发起截图和查询状态。

在实际 2560×1440、1.25 倍缩放的 niri 桌面复测安装入口与源码入口的打开、点击切页。严格入口还在专用 niri、KWin Wayland、X11（rootful Xwayland + Openbox）会话验证设置保存、全屏及区域截图、PNG 尺寸和标注像素。`effects_follow_pointer_over_stacked_history` 会在松开鼠标前检查笔迹是否更新，叠加 16 笔效果后再测画笔、荧光笔和橡皮。大面积跨入未缓存区域的效果仍比普通笔迹耗时。这些常规场景不保证任意大的图或任意外部 OCR 都能在硬限额下完成。

复验请在专用桌面串行运行 `gpui_settings_capture_and_memory` 和 `effects_follow_pointer_over_stacked_history`（均为默认忽略的交互测试），不要在正在工作的桌面注入输入。
