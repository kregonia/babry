# Babry 工作台

**`babry --gui`** 打开工作台；**`babry --settings`** 直达设置。原来的 `babry` 命令仍立即截图。工作台保留独立的 GPUI 进程，使用软件绘制：Wayland 经 `wl_shm` 提交，X11 分条上传，不初始化 Vulkan。原生编辑器与后台不加载 GPUI。

| 页面 | 浅色 | 深色 |
| --- | --- | --- |
| 截图 | [工作台](../../docs/images/workbench/home.png) | [工作台](../../docs/images/workbench/home-dark.png) |
| 常规设置 | [设置列表](../../docs/images/workbench/general.png) | [设置列表](../../docs/images/workbench/general-dark.png) |
| 标注工具 | [画笔设置](../../docs/images/workbench/tools-light.png) | [标注工具（深色）](../../docs/images/workbench/saved-settings.png) |

另见 [浅色 OCR 设置](../../docs/images/workbench/ocr.png)、[深色 OCR 设置](../../docs/images/workbench/ocr-dark.png)、[原生底栏（深色）](../../docs/images/workbench/toolbar.png) 与 [原生底栏（浅色）](../../docs/images/workbench/toolbar-light.png)。图片均截自真实窗口与原生渲染管线。

## 使用

1. 在「常规设置」中选择明暗外观，工作台会即时预览。保存后截图工具栏也会使用此设置。界面主题在保存后切换，部分主题只更改截图工具栏。Wayland 下可调整工作台渲染像素上限，超出上限时界面可能变模糊，截图分辨率不受影响。
2. 在「标注工具」页选择工具。将鼠标停在滑块手柄上可查看当前样张，按住拖动时气泡跟随手柄并实时更新，松手后消失。用方向键或默认值旁的加减按钮微调时，气泡会短暂显示。
3. 点击「保存更改」或按 `Ctrl+S` 写入 `$XDG_CONFIG_HOME/babry/config.toml`（通常为 `~/.config/babry/config.toml`）。「撤销更改」会丢弃各页未保存的编辑。如果配置文件已被其他程序修改，请先记下改动，再依次点击「撤销更改」和「重新载入」。
4. 在「截图」页启动区域或全屏截图。工作台会先退出，原生底栏保留拖动把手和独立子菜单；宽屏时快捷色与工具同排，窄屏回到参数行。

### 如何读预览气泡

气泡按编辑器实际绘制的尺寸显示样张。X11 下调整窗口 DPI 只改变界面大小。大笔宽或大字号超出可用空间时，断边和「原大局部」表示只显示了一部分，完整数值仍可见。荧光笔还会显示实际落笔的物理像素宽度。

马赛克和模糊使用合成风景图。调节粗细时，轮廓标出笔刷作用范围。调节「马赛克块」和「模糊度」时，整幅样张展示效果，方便比较相邻档位。自定义范围超出编辑器的生效范围时，气泡同时标出实际生效值。

## OCR 引擎

在「偏好设置 → 文字识别」中安装或选择识别引擎。新配置下推荐 `paddle-ocr-1.8`，点击「安装」才开始下载。已配置的外部命令或 Unix Socket 会保留在列表中。启用 OCR 并保存后，截图工具栏会显示 OCR 按钮。

「已选」表示在当前设置中选中了该引擎。切换引擎、重命名或编辑自定义配置后需保存。安装会立即使用当前选择的镜像。安装完成时如果没有其他未保存的更改，工作台会保存并启用新引擎，否则请点击「保存更改」使选择生效。

| 预设 | 本地运行方式 | 安装条件 |
| --- | --- | --- |
| [PaddleOCR-VL-1.8](https://www.paddleocr.ai/main/en/version3.x/algorithm/PaddleOCR-VL/PaddleOCR-VL-1.8.html) | 使用 Transformers 识别选区中的文字，返回整段文本。支持自动选择或手动指定设备。 | Linux x86_64，Python 3.11–3.14，下载约 2–9 GB，GPU 版建议至少预留 20 GB |
| [PP-OCRv5 Mobile 检测](https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_det_onnx)与[文字识别](https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_rec_onnx) | 返回文字、行框和置信度。CPU 使用 ONNX Runtime，GPU 使用 PaddlePaddle 提供的 safetensors 模型和 PyTorch。 | Linux x86_64，Python 3.11–3.14，CPU 版下载约 150 MB，GPU 版另需数 GB |
| [Tesseract](https://github.com/tesseract-ocr/tesseract) | 使用 [tesserocr](https://pypi.org/project/tesserocr/) 内的原生库及 [tessdata_fast](https://github.com/tesseract-ocr/tessdata_fast) 的简体中文和英文数据，返回文字、词框和置信度。 | Linux x86_64，Python 3.10–3.15，下载约 12 MB |

每个内置引擎都有独立的「设备」面板。自动模式按 NVIDIA CUDA、AMD ROCm、Intel XPU、CPU 的顺序检查。手动选择只尝试指定的加速设备，不可用时仍会尝试 CPU。Tesseract 仅支持 CPU。自定义命令和 Socket 服务自行管理设备。

「重新检测」只检查硬件和驱动，显示预计使用的设备。「应用设备」会立即更新设备偏好，必要时重新安装并验证运行库和模型。加速失败时可能改用 CPU。「最近使用」取自安装验证或运行记录，即使后台已停止也可以查看。

NVIDIA 使用 CUDA 13 构建，AMD 使用 ROCm 7.2 构建，需要能访问渲染节点和 `/dev/kfd`。Intel 使用 XPU 构建，需要可用的 Level Zero 驱动与加载器（Arch / CachyOS 上为 `intel-compute-runtime` 和 `level-zero-loader`）。部分早期核显能被系统检测到，但不在 PyTorch 官方支持范围内。首次编译可能需要数分钟，安装会实际运行模型后再确定后端。安装器只安装用户目录下的运行库，不修改系统显卡驱动。ROCm 的 PyTorch 包本身约 6.2 GB。磁盘或网络有限时，可为 Mobile 单独选择 CPU。

进度条分阶段显示。模型和预置包按实际字节计数，并核对 SHA-256。Paddle 的 uv 运行库安装阶段按已完成的大组件计数。识别在本机完成。安装器、模型、脚本和缓存都在 `$HOME/.config/babry/ocr/` 下，无需 sudo。Python 主次版本变化后可能需要卸载并重新安装预设。

### 后台运行

「常规设置」和「文字识别」都有 **OCR 后台随 Babry 启动** 开关。点击「保存更改」后，启动偏好写入 `[ocr]` 下的 `autostart`，默认值为 `true`。旧版配置中只有 `background` 时沿用该值。安装、切换引擎或修改推理设备时保留这项偏好。

- 开启后，Babry 启动时会预加载当前已启用且支持后台管理的引擎。使用 `babry --daemon` 时，每次启动后台只预加载一次。未运行常驻后台时，独立启动工作台、设置、截图或图片编辑器都会检查开关。
- 关闭后，仍可手动启动引擎。内置引擎可复用已运行的进程，也可按次识别。关闭开关不会隐藏工具栏 OCR 按钮。
- 「文字识别」页的「启动」或「停止」根据实际状态显示，立即操作当前引擎，保留自启动偏好。关闭设置窗口时，已运行的模型会继续常驻。退出 Babry 常驻后台时会停止当前托管的 OCR 进程。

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

「自定义 OCR」与「重命名」使用 zenity。仅添加信任的 Shell 命令，例如 `my-ocr {image}`。请勿为 `{image}` 加引号，Babry 会将它替换为 `"$1"`，通过第一个位置参数传入 PNG 路径。如果使用参数数组，省略占位符时 Babry 会在末尾追加路径。命令应将纯文本或 `babry-ocr/v1` JSON 写入标准输出。当前识别接口写入 `[ocr]`，预设别名与自定义列表保存在 `[gui.ocr]`。

卸载内置识别引擎会立即清理该引擎的模型、运行库和私有缓存。移除自定义配置需保存后生效，外部程序和文件会保留。关闭 OCR 或移除所选识别引擎会同时停用翻译，重新启用 OCR 后需单独启用翻译。

## 文本翻译

打开「偏好设置 → 文本翻译」。可以提前配置镜像和安装翻译引擎。使用翻译前请先启用 OCR。安装完成时，如果已启用 OCR 且没有其他未保存的更改，工作台会自动保存并启用翻译。若有未保存的更改，请先核对所选引擎再保存。

**「识别后自动翻译」默认开启。** 翻译可用时，识别完成后会自动把识别全文交给所选引擎。即使「复制后行为」选了「关闭编辑器」，首次自动复制后也会保留结果等待译文。之后手动复制成功时仍按设置处理。

如需手动翻译，请关闭「识别后自动翻译」，在「常规设置」或「文字识别」中将「复制后行为」设为「保留结果」，保存后点击识别结果框中的「译」。如果选择「关闭编辑器」，首次自动复制成功后编辑器就会退出。

| 预设 | 运行方式 | 说明 |
| --- | --- | --- |
| **NLLB-200 本地模型** | 通过 CTranslate2 在本机使用 CPU 翻译，可常驻后台 | 模型约 650 MB，下载后可离线使用 |
| **Ollama / OpenAI 兼容服务** | 将识别全文发送至配置的服务地址 | 需自备服务和模型，Babry 只安装连接脚本及配置 |
| **Bing 翻译（联网）** | 将识别全文发送至 Bing | 支持自动语言检测，无需本地模型 |
| **Google 翻译（联网）** | 将识别全文发送至 Google | 无需本地模型 |
| **自定义命令 / Socket** | 由所配置的脚本或服务处理全文 | 命令支持 JSON 或纯文本输入，Unix Socket 始终接收 JSON |

**Ollama 配置**支持 Ollama 或 OpenAI 兼容的 `/v1` 服务地址。地址或模型名留空时沿用原值。点击确定会立即重写 `settings.json`，只保留地址和模型名。若手动添加了 `api_key`、`api_style` 等字段，请直接编辑该文件，避免覆盖。

- **内置翻译引擎**的文件在 `~/.config/babry/translate/<引擎名>/` 下。卸载会删除该目录，包括 NLLB 本地模型或 Ollama 连接配置。外部服务及其模型不受影响。移除自定义配置后需保存。
- **下载镜像**仅用于安装 NLLB-200。安装器依次查找 `uv`、`python3 -m venv` 和本地 `pip3` 或 `pip`。未指定镜像时，翻译安装器会读取 `BABRY_PIP_MIRROR` 和 `BABRY_HF_MIRROR`，缺省时分别沿用安装工具的源配置和 Hugging Face 的 `HF_ENDPOINT` 或官方源。镜像选择不会改变翻译请求的目的地。
- **翻译后台随 Babry 启动**适用于 NLLB-200 和支持后台管理的自定义引擎。Bing、Google 和 Ollama 按需调用。在工作台管理自定义翻译后台需配置 `start_command`、`kill_command` 和 `status_command`。
- 翻译结果框提供更多**目标语言**，切换后会尝试保存所选语言。翻译默认超时 10 秒。目标语言、识别超时或翻译超时不在工作台的快捷选项中时，设置页会另行显示当前值。
- 运行时参数写入 `[translate]`，预设别名与自定义列表写入 `[gui.translate]`。完整输入输出规范见 [翻译插件协议](../../docs/translate-protocol.md) 与 [主题与 UI 外挂协议](../../docs/theme-protocol.md)。

## 安装与资源限制

[完整包和源码安装步骤](../../docs/guide.md#快速开始)。完整包内 `install.sh` 安装桌面入口、启动器和两个 systemd 用户单元。`babry` 启动器默认启用严格预算：`babry-background.slice`（后台与工作台合计 **79,953,920 B**）和 `babry.slice`（截图及工作台合计 **159,973,376 B**），均禁用 swap。单文件 CLI、未安装的 `bin/babry` 和直接构建的二进制默认不施加硬限额。严格入口与非严格入口不共用 daemon，请通过同一入口启动后台、发起截图和查询状态。

在实际 2560×1440、1.25 倍缩放的 niri 桌面复测安装入口与源码入口的打开、点击切页。严格入口还在专用 niri、KWin Wayland、X11（rootful Xwayland + Openbox）会话验证设置保存、全屏及区域截图、PNG 尺寸和标注像素。`effects_follow_pointer_over_stacked_history` 会在松开鼠标前检查笔迹是否更新，叠加 16 笔效果后再测画笔、荧光笔和橡皮。大面积跨入未缓存区域的效果仍比普通笔迹耗时。这些常规场景不保证任意大的图或任意外部 OCR 都能在硬限额下完成。

复验请在专用桌面串行运行 `gpui_settings_capture_and_memory` 和 `effects_follow_pointer_over_stacked_history`（均为默认忽略的交互测试），不要在正在工作的桌面注入输入。
