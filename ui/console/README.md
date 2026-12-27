# Babry 工作台

**`babry --gui`** 打开工作台；**`babry --settings`** 直达设置。原来的 `babry` 命令仍立即截图。工作台保留独立的 GPUI 进程，使用软件绘制：Wayland 经 `wl_shm` 提交，X11 分条上传，不初始化 Vulkan。原生编辑器与后台不加载 GPUI。

| 页面 | 浅色 | 深色 |
| --- | --- | --- |
| 截图 | [工作台](../docs/images/workbench/home.png) | [工作台](../docs/images/workbench/home-dark.png) |
| 常规设置 | [设置列表](../docs/images/workbench/general.png) | [设置列表](../docs/images/workbench/general-dark.png) |
| 标注工具 | [画笔设置](../docs/images/workbench/tools-light.png) | [标注工具（深色）](../docs/images/workbench/saved-settings.png) |

另见 [浅色 OCR 设置](../docs/images/workbench/ocr.png)、[深色 OCR 设置](../docs/images/workbench/ocr-dark.png)、[原生底栏（深色）](../docs/images/workbench/toolbar.png) 与 [原生底栏（浅色）](../docs/images/workbench/toolbar-light.png)。图片均截自真实窗口与原生渲染管线。

## 使用

1. 在常规设置中更改外观（跟随系统 / 浅色 / 深色）、渲染像素上限（默认自动按显示器分辨率适配，避免 Wayland 最大化发糊；也可手动调节）、保存位置或 niri 边框。主题与原生截图编辑工具栏同步生效；OCR 通过外部命令或 Unix Socket 提供，没有后端时不会显示不可用的识别按钮。
2. 在「标注工具」页选择工具。将鼠标停在滑块手柄上可查看当前样张，按住拖动时气泡跟随手柄并实时更新，松手后消失。用方向键或默认值旁的加减按钮微调时，气泡会短暂显示。
3. 点击「保存更改」或 `Ctrl+S` 写入 `$XDG_CONFIG_HOME/babry/config.toml`（通常为 `~/.config/babry/config.toml`）。未保存时可撤销；退出保护会避免丢失草稿。
4. 在「截图」页启动区域或全屏截图。工作台会先退出，原生底栏保留拖动把手和独立子菜单；宽屏时快捷色与工具同排，窄屏回到参数行。

### 如何读预览气泡

气泡显示设置值，按窗口所在显示器的缩放比例绘制。大笔宽或大字号超出可用空间时，断边和「原大局部」表示只显示了一部分，完整数值仍可见。荧光笔还会显示实际落笔的物理像素宽度。

马赛克和模糊使用合成风景图。调节粗细时，轮廓标出笔刷作用范围。调节「马赛克块」和「模糊度」时，整幅样张展示效果，方便比较相邻档位。自定义范围超出编辑器的生效范围时，气泡同时标出实际生效值。

## OCR 引擎

打开「偏好设置 → OCR 识别」。新配置默认推荐 `paddle-ocr-1.8`，点击「一键安装」才下载。已配置的外部命令或 Unix Socket 会保留在列表中。安装成功自动启用并保存，有其他未保存编辑时，需点击「保存更改」。切换、改名和自定义命令也需保存。

| 预设 | 本地运行方式 | 安装条件 |
| --- | --- | --- |
| [PaddleOCR-VL-1.8](https://www.paddleocr.ai/main/en/version3.x/algorithm/PaddleOCR-VL/PaddleOCR-VL-1.8.html) | Transformers 对选区识别，返回整段文本。支持自动选卡或逐个指定设备。 | Linux x86_64，Python 3.11–3.14，下载约 2–9 GB，GPU 版建议至少预留 20 GB |
| [PP-OCRv5 Mobile 检测](https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx)与[文字识别](https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_rec_onnx) | 返回文字、行框和置信度。CPU 使用 ONNX Runtime，GPU 使用 PaddlePaddle 提供的 safetensors 模型和 PyTorch。 | Linux x86_64，Python 3.11–3.14，CPU 版下载约 150 MB，GPU 版另需数 GB |
| [Tesseract](https://github.com/tesseract-ocr/tesseract) | [tesserocr](https://pypi.org/project/tesserocr/) 内的原生库和 [tessdata_fast](https://github.com/tesseract-ocr/tessdata_fast) 简中、英文数据，返回文字、词框和置信度。 | Linux x86_64，Python 3.10–3.15，下载约 12 MB |

每个内置引擎都有独立的「设备」面板。自动模式按 NVIDIA CUDA、AMD ROCm、Intel XPU、CPU 的顺序检查。手动选择只尝试指定的设备。Tesseract 的预编译库仅支持 CPU，选择加速器时会说明原因。「重新检测」只检查硬件和驱动。点击「应用设备」后，安装器会验证运行库和模型，设备不可用、加速库安装失败或初始化失败时回退 CPU。运行中加速失败也会尝试用 CPU 重新处理当次图片。面板分别显示所选设备和实际后端。自定义命令和 Socket 服务自行管理设备。

NVIDIA 使用 CUDA 13 构建，AMD 使用 ROCm 7.2 构建，需要能访问渲染节点和 `/dev/kfd`。Intel 使用 XPU 构建，需要可用的 Level Zero 驱动与加载器（Arch / CachyOS 上为 `intel-compute-runtime` 和 `level-zero-loader`）。部分早期核显能被系统检测到，但不在 PyTorch 官方支持范围内。首次编译可能需要数分钟，安装会实际运行模型后再确定后端。安装器只安装用户目录下的运行库，不修改系统显卡驱动。ROCm 的 PyTorch 包本身约 6.2 GB。磁盘或网络有限时，可为 Mobile 单独选择 CPU。

进度条分阶段显示。模型和预置包按实际字节计数，并核对 SHA-256。Paddle 的 uv 运行库安装阶段按已完成的大组件计数。识别在本机完成。安装器、模型、脚本和缓存都在 `$HOME/.config/babry/ocr/` 下，无需 sudo。Python 主次版本变化后可能需要删除并重新安装预设。

### 后台运行

「常规设置」和「OCR 识别」都有 **OCR 随 Babry 启动** 开关。点击「保存更改」后，启动偏好写入 `[ocr]` 下的 `autostart`，默认值为 `true`。旧版配置中只有 `background` 时沿用该值。安装、切换引擎或修改推理设备时保留这项偏好。

- 开启后，Babry 启动时会预加载当前已启用且支持后台管理的引擎。使用 `babry --daemon` 时，每次启动后台只预加载一次。未运行常驻后台时，独立启动工作台、设置、截图或图片编辑器都会检查开关。
- 关闭后，仍可手动启动引擎。内置引擎可复用已运行的进程，也可按次识别。关闭开关不会隐藏工具栏 OCR 按钮。
- 「OCR 识别」页的「启动」或「杀死」根据实际状态显示，立即操作当前引擎，保留自启动偏好。关闭设置窗口时，已运行的模型会继续常驻。退出 Babry 常驻后台时会停止当前托管的 OCR 进程。

识别默认超时为 3 秒。大型模型首次加载可能需要较长时间，可以在状态变为「运行中」后再识别，或把超时调为 30 秒或 90 秒。

自定义引擎如需在设置页启停，请在配置文件的 `[ocr]` 下同时提供 `start_command` 和 `kill_command`。识别依然使用原有的 `command` 或 `socket`。例如下面的服务会自行转入后台，需要提供状态查询命令。

```toml
[ocr]
autostart = true
command = ["my-ocr-client", "{image}"]
start_command = "systemctl --user start my-ocr.service"
kill_command = "systemctl --user stop my-ocr.service"
status_command = "systemctl --user is-active --quiet my-ocr.service"
```

`status_command` 返回 0 表示运行中，1 或 3 表示已停止。若启动命令本身保持前台运行，可省略状态查询，使用 `start_command = "exec my-ocr-server"` 和 `kill_command = 'kill "$BABRY_OCR_PID"'`。Babry 会检查进程号和启动时间。控制命令由用户自己的 Shell 配置提供，只填写可信命令。完全不提供后台命令时，现有自定义识别功能保持可用，Babry 不管理其进程。

「自定义 OCR」与「改名」使用 zenity。仅添加信任的 Shell 命令，例如 `my-ocr {image}`。Babry 将未加引号的 `{image}` 替换为带引号的 PNG 路径，读取标准输出中的文本或 `babry-ocr/v1` JSON。当前识别接口写入 `[ocr]`，预设别名与自定义列表保存在 `[gui.ocr]`。

删除内置引擎会立即停用该引擎并清理它的模型、运行库和私有缓存，预设仍可重新安装。删除自定义 OCR 仅移除配置，保留外部脚本和文件。

## 翻译识别（`babry-translate/v1`）

打开「偏好设置 → 翻译识别」（与「OCR 识别」并列）。**翻译识别依赖 OCR 启用**：当 OCR 未启用时，控制台仍可预先安装翻译引擎与配置镜像，但开关、自动翻译与后台启动均会被门控；关闭或移除当前 OCR 引擎时会自动停用翻译。

| 预设 | 运行方式 | 说明 |
| --- | --- | --- |
| **NLLB-200 本地模型** | CTranslate2 int8 离线神经翻译，支持常驻后台 | 约 650 MB，CPU / CUDA |
| **Ollama 本地大模型** | 调用本机 Ollama / OpenAI `/v1` 兼容端点 | 零额外下载，支持配置服务地址与模型名 |
| **Bing 翻译（联网）** | 网页端 `ttranslatev3` 会话接口（`cn.bing.com` / `www.bing.com`） | 自动语言检测，无需安装模型 |
| **Google 翻译（联网）** | `batchexecute` RPC 接口（含回退） | 响应迅速，无需安装模型 |
| **自定义命令 / Socket** | 接入任意兼容 `babry-translate/v1` 的脚本或服务 | 支持 `input = "json" / "text"` 与 `format = "auto" / "json" / "text"` |

- **依赖隔离与镜像**：所有内置翻译适配器、模型与私有缓存均保存在 `$HOME/.config/babry/translate/` 下。安装 NLLB-200 时按 `uv` → `python3 -m venv` → 本地 `pip3`/`pip --target` 顺序选择依赖环境，并支持 **PyPI 镜像**（官方 / 清华 / 阿里 / 中科大 / 自定义）与 **HuggingFace 镜像**（官方 / HF-Mirror / 自定义）。
- **后台与行为**：支持「翻译随 Babry 启动」（`[translate].autostart`）、「OCR 后自动翻译」（`auto_translate`，开启时识别完成即异步翻译，关闭时由左侧「译」按钮手动触发）、默认目标语言及超时设置（`5 秒 / 10 秒 / 30 秒 / 60 秒`，默认 `10 秒`）。自定义引擎可配置 `start_command`、`kill_command`、`status_command` 由控制台管理启停。
- **配置键与协议**：运行时参数写入 `[translate]`，预设别名与自定义列表写入 `[gui.translate]`。完整输入输出规范见 [翻译插件协议](../../docs/translate-protocol.md) 与 [主题与 UI 外挂协议](../../docs/theme-protocol.md)。

## 安装与资源限制

[完整包和源码安装步骤](../../docs/guide.md#快速开始)。完整包内 `install.sh` 安装桌面入口、启动器和两个 systemd 用户单元。`babry` 启动器默认启用严格预算：`babry-background.slice`（后台与工作台合计 **79,953,920 B**）和 `babry.slice`（截图及工作台合计 **159,973,376 B**），均禁用 swap。单文件 CLI、未安装的 `bin/babry` 和直接构建的二进制默认不施加硬限额。严格入口与非严格入口不共用 daemon，请通过同一入口启动后台、发起截图和查询状态。

在实际 2560×1440、1.25 倍缩放的 niri 桌面复测安装入口与源码入口的打开、点击切页。严格入口还在专用 niri、KWin Wayland、X11（rootful Xwayland + Openbox）会话验证设置保存、全屏及区域截图、PNG 尺寸和标注像素。`effects_follow_pointer_over_stacked_history` 会在松开鼠标前检查笔迹是否更新，叠加 16 笔效果后再测画笔、荧光笔和橡皮。大面积跨入未缓存区域的效果仍比普通笔迹耗时。这些常规场景不保证任意大的图或任意外部 OCR 都能在硬限额下完成。

复验请在专用桌面串行运行 `gpui_settings_capture_and_memory` 和 `effects_follow_pointer_over_stacked_history`（均为默认忽略的交互测试），不要在正在工作的桌面注入输入。
