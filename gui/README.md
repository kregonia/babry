# Babry 工作台（预览）

分支 `experimental/gpui-center`，基于 Babry 0.3.1。左上角不显示 Logo，固定左栏直接从「工作区」开始。常规设置按「外观与存储」「智能选区」「OCR 文字识别」分组，标注工具按笔迹、形状、标注、隐私排列为可直接点选的标签。窗口较窄时只缩小侧栏和内边距，不隐藏导航文字。常规设置和工具页下方的保存栏独立于滚动内容。

| 页面 | 浅色 | 深色 |
| --- | --- | --- |
| 截图 | [工作台](../docs/images/gpui-preview/home.png) | [工作台](../docs/images/gpui-preview/home-dark.png) |
| 常规设置 | [设置列表](../docs/images/gpui-preview/general.png) | [设置列表](../docs/images/gpui-preview/general-dark.png) |
| 标注工具 | [画笔设置](../docs/images/gpui-preview/tools-light.png) | [保存后的 10 px 画笔](../docs/images/gpui-preview/saved-settings.png) |

另见 [OCR 设置](../docs/images/gpui-preview/ocr.png) 和 [原生截图底栏与形状菜单](../docs/images/gpui-preview/toolbar.png)。截图均裁自 KWin Wayland 交互测试中的实际桌面。底栏沿用原生矢量图标、把手和独立子菜单；宽屏时快捷色与工具同排，下一行显示粗细／字号，空间不足时色板回到参数行。

## 启动

依赖已缓存时，在仓库根目录执行 `gui/build.sh`，两个 Cargo 项目分别离线、锁定构建。执行 `gui/install-preview.sh` 安装用户级桌面入口和资源限制单元；需 systemd 用户会话、cgroup v2 和可工作的 Vulkan 驱动。选取文件或目录使用桌面文件选择器 portal。

从应用菜单打开 **Babry 工作台（预览）**；终端的等价入口是 `~/.local/bin/babry-preview --gui`，直接打开设置用 `--settings`。不会覆盖 `/usr/bin/babry`。保存设置会写入与 CLI 共用的 `$XDG_CONFIG_HOME/babry/config.toml`（缺省 `~/.config/babry/config.toml`）。不想改变日常配置时可用 `XDG_CONFIG_HOME="$(mktemp -d)" ~/.local/bin/babry-preview --gui` 单独体验。

## 验收

1. 在**常规设置**切换系统、浅色或深色；点击「保存更改」，关闭再打开检查外观。保存前点「撤销更改」应恢复原设置。
2. 在**标注工具**中选画笔，拖动默认粗细滑杆，用方向键或加减按钮微调。样张用于比较效果，大笔宽会缩小展示。设置不会改变已有截图。
3. 保存后，在左栏切到**截图**，点击右侧「全屏截图」一行，进入原生编辑器；画一笔后 `Ctrl+S`。工作台不应出现在导出的 PNG 中。

### 内存口径

已安装的 `babry-preview` 将工作台与后台放入上限 **79,953,920 字节**的子 slice，预览版全部进程共用上限 **159,973,376 字节**的父 slice。直接运行 `target/release/babry` 是开发入口，默认不施加这两个限额。硬限额不是任意尺寸图像都能处理的保证，超大图像或系统资源不足时操作可能失败。

本次在 2560×1440 的隔离桌面上，从打开工作台、切换外观、重开设置到截图导出，按测试进程组合计 RSS（十进制 MB，不含合成器及独立显存）：

| 阶段 | KWin Wayland | X11（rootful Xwayland + Openbox） |
| --- | ---: | ---: |
| 空闲后台 | 6.00 | 6.00 |
| 工作台／设置 | 55.57 | 54.09 |
| 全屏编辑 | 43.90 | 69.60 |
| 区域截图流程（含交接） | 59.93 | 71.16 |

严格入口分两次独立验收：包含核显共享内存在内的 cgroup `memory.peak` 与 RSS 不同。Wayland 后台／工作台子组峰值 **61.03 MB**，全流程父组 **78.03 MB**；X11 分别为 **68.16 MB** 和 **70.68 MB**，两次 `oom_kill` 均为 0。

两端均以真实指针拖动滑杆、键盘微调到 10 px，在导出 PNG 中测得笔迹宽度 **10 个物理像素**，并验证通过底栏形状菜单和快捷色绘制的蓝色矩形。真实交互回归 `gpui_settings_capture_and_memory` 会发送输入，请只在专用桌面运行。
