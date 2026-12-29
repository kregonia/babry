<div align="center">
  <img src="docs/images/babry-mark.svg" width="84" height="84" alt="Babry 的小鸟与叶片标志">
  <h1>Babry</h1>
  <p><b>把鼠标移到想截的地方，滚轮换范围，单击开始标注。</b></p>
  <p>为 Linux 桌面打造的截图工具，支持智能选区、滚动长截图、贴图和本地文字识别。</p>
  <p>
    <a href="https://babry.kregonia.shop"><img src="https://img.shields.io/badge/官网-babry.kregonia.shop-357cc2" alt="Babry 官网"></a>
    <a href="https://github.com/kregonia/babry/releases/latest"><img src="https://img.shields.io/github/v/release/kregonia/babry?label=Babry&amp;color=e71a5a" alt="最新版本"></a>
    <a href="https://aur.archlinux.org/packages/babry-bin"><img src="https://img.shields.io/aur/version/babry-bin?label=AUR&amp;color=267abb" alt="AUR babry-bin"></a>
    <a href="Cargo.toml"><img src="https://img.shields.io/badge/Rust-2024-b85838" alt="Rust 2024"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-626a80" alt="Apache 2.0"></a>
  </p>
  <p>
    <a href="https://babry.kregonia.shop">官方网站</a> ·
    <a href="#快速开始">快速开始</a> ·
    <a href="#从选区到贴图">截图与标注</a> ·
    <a href="#本地文字识别">本地 OCR</a> ·
    <a href="#截图工作台">工作台</a> ·
    <a href="docs/guide.md">使用指南</a> ·
    <a href="docs/theme-protocol.md">主题协议</a> ·
    <a href="docs/translate-protocol.md">翻译协议</a> ·
    <a href="docs/development.md">开发指南</a>
  </p>
  <img src="docs/images/selection-editor.png" width="100%" alt="Babry 深色编辑器实拍，在日落山景的选区里用白色箭头和文字标出山顶">
  <p><sub>在原选区画箭头、输入文字，再按 Ctrl+C 复制。导出的图片只包含选区与标注。</sub></p>
</div>

## 快速开始

| 你的桌面 | 安装方式 |
| --- | --- |
| **Arch Linux** | 用 `yay -S babry-bin` 或 `paru -S babry-bin` 安装 [AUR 完整版](https://aur.archlinux.org/packages/babry-bin) |
| **其他 Linux x86-64** | 下载 [工作台与编辑器](https://github.com/kregonia/babry/releases/download/v0.9.1/babry-amd64-linux-v0.9.1.tar.gz) 和 [SHA256SUMS](https://github.com/kregonia/babry/releases/download/v0.9.1/SHA256SUMS)，按下方步骤安装 |
| **NixOS** | `nix run github:kregonia/babry` 直接截图，或 [启用 NixOS 模块](docs/guide.md#快速开始)。Flake 仅提供原生版 |
| **自行编译** | [构建工作台与编辑器](docs/guide.md#快速开始)，或在仓库根目录运行 `cargo build --release --locked` 只构建原生版 |

<details>
<summary><b>校验、解压与安装 Linux 完整版</b></summary>

升级前先保存正在编辑的图片。如果启用了常驻后台，用旧版运行 `babry --stop-daemon`。把压缩包和校验文件放在同一目录，从该目录执行以下命令。

```sh
sha256sum -c --ignore-missing SHA256SUMS &&
tar -xzf babry-amd64-linux-v0.9.1.tar.gz &&
./babry-amd64-linux-v0.9.1/install.sh
~/.local/bin/babry --gui
```

安装器需要 Python 3、systemd 用户会话和 cgroup v2。也可解压后直接运行 `./babry-amd64-linux-v0.9.1/bin/babry --gui` 试用。直接运行不会启用安装器配置的内存上限。[单文件下载](https://github.com/kregonia/babry/releases/tag/v0.9.1) 仅含原生编辑器和命令行。

</details>

**第一次截图**　运行 `babry`，将指针停在一个按钮、面板或窗口上。滚轮向上扩大选区，向下缩小。单击确认，或按住左键拖出自己的范围。按 <kbd>Ctrl</kbd> + <kbd>C</kbd> 复制，或按 <kbd>Ctrl</kbd> + <kbd>S</kbd> 保存（支持 PNG / JXL / JPG）。

**桌面支持**　Wayland 下支持 niri、Hyprland 和 KDE Plasma 6.8+。复制图片需要 `wl-clipboard`。X11 自带剪贴板支持，选区依靠图像分析，文字工具暂不支持 XIM 输入法。[桌面差异与多显示器](docs/guide.md#合成器与多显示器)

## 从选区到贴图

| 想做什么 | 操作 |
| --- | --- |
| 截一张卡片 | 悬停后向上滚到整张卡片，向下滚回内部控件。单击或按 <kbd>Enter</kbd> 确认 |
| 微调选区 | 用方向键移动 1 像素，按住 <kbd>Ctrl</kbd> 向外扩展对应边，加按 <kbd>Shift</kbd> 向内收回。[选区快捷键](docs/guide.md#按像素微调) |
| 标出操作顺序 | 选序号工具连续点击，或用箭头指向目标。框图可直接拖边框移动/缩放/旋转，已输入文字可单击或双击二次编辑，<kbd>Ctrl</kbd> + <kbd>Enter</kbd> 确认 |
| 隐私打码 | 点「马赛克/模糊 ▾」顶部切换马赛克或高斯模糊，下方可选画笔、矩形、方形、圆形与椭圆，独立调节块大小/模糊度；形状打码支持选中移动、缩放与旋转 |
| 截完整页面 | 选中一个滚动区域，点长截图，向下滚动时在侧边实时预览。拖动上下手柄[边截边裁](docs/guide.md#长截图预览与裁剪)，停止后仍可调整或重置 |
| 留一份对照 | 点图钉把截图置顶。滚轮缩放，<kbd>0</kbd> 还原，<kbd>E</kbd> 重新编辑，<kbd>Esc</kbd> 关闭 |
| 切换界面主题 | 内置默认磨砂玻璃与 Snipaste 0px 经典双主题，在 `babry --settings` 一键切换，并支持通过 [主题协议](docs/theme-protocol.md) 接入第三方 HUD 与控制台 |
| 减少重复操作 | 运行 `babry --daemon`，左击托盘图标直接截图，右击打开菜单。[登录时自动启动](docs/guide.md#常驻后台加速唤起) |

<details>
<summary><b>查看原位文字、形状菜单与取色器</b></summary>

![在山顶箭头旁原位输入文字](docs/images/inline-text.png)

点工具旁的箭头切换矩形、圆形、方形、直线与箭头。用 <kbd>Ctrl</kbd> + <kbd>Z</kbd> 撤销，<kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>Z</kbd> 重做。

![深色工具栏展开形状菜单](docs/images/workbench/toolbar.png)

点彩色圆环打开 32 色色板。切到「自定义」可输入 HEX、调整透明度，或用吸管从截图和已有标注上取色。

![浅色工具栏的色板与深色工具栏的自定义颜色面板](docs/images/color-picker.png)

</details>

## 本地文字识别

在 `babry --settings` 的「文字识别」页安装或选择引擎，启用 OCR 后点击「保存更改」。点击截图工具栏的 OCR 按钮，识别成功后会自动复制全文。默认保留识别结果，你也可以**拖选其中一句**再按 <kbd>Ctrl</kbd> + <kbd>C</kbd>。

![Tesseract 将英文原图中跨两行的句子合并为一行，结果面板只选中这一句](docs/images/ocr-selection.png)

上图中，原文最后两行是同一句话。开启「合并断行」后，可以一次复制整句。遇到代码或表格，关闭此选项可保留引擎返回的换行。

| 引擎 | 怎么选 |
| --- | --- |
| **PaddleOCR-VL-1.8** | 默认推荐，按整块选区返回文字，模型和运行库需要较多磁盘空间 |
| **PP-OCRv5 Mobile** | 需要行框与置信度时可选，CPU 版下载约 150 MB |
| **Tesseract** | 使用 CPU，含简体中文与英文数据，下载约 12 MB |
| **自定义** | 接入本地命令或 Unix Socket，可配置自己的启动、停止与状态查询命令 |

在「常规设置」或「文字识别」中切换 **OCR 后台随 Babry 启动**，保存后下次启动生效。默认开启，也可在 `[ocr]` 下设置 `autostart = false`。在「OCR 后台」点「启动」或「停止」可立即管理当前进程，不影响启动偏好。识别默认超时为 **3 秒**，首次加载大型模型时，等到显示「运行中」再试。[后台设置说明](docs/guide.md#ocr-后台)

内置 OCR 引擎在本机识别。Paddle 预设支持按设备检测 CUDA、ROCm 和 XPU，加速不可用时尝试改用 CPU。[安装条件、设备选择与后台配置](ui/console/README.md#ocr-引擎)

### OCR 翻译插件（`babry-translate/v1`）

在「文本翻译」页安装或选择翻译引擎。启用 OCR 和翻译后，默认自动翻译识别全文。若要手动翻译，关闭「识别后自动翻译」，将「复制后行为」设为「保留结果」，再点识别结果框中的「译」。在工作台关闭 OCR 会同时停用翻译，重新启用 OCR 后需单独开启翻译。

**识别文字的去向取决于翻译引擎。** NLLB-200 在本机翻译。选择 Bing 或 Google 时，Babry 会将识别出的全文发送给所选服务。使用 Ollama 或 OpenAI 兼容服务时，全文会发送到配置的服务地址。也可接入自定义命令或 Unix Socket。详见 [工作台说明](ui/console/README.md#文本翻译) 和 [翻译协议](docs/translate-protocol.md)。

## 截图工作台

从应用菜单打开 **Babry 截图**，或运行 `babry --gui`。工作台可以打开已有图片、粘贴剪贴板内容、管理常用工具。直接运行 `babry` 会跳过工作台。

<table>
  <tr>
    <td width="50%"><img src="docs/images/workbench/home.png" alt="浅色截图工作台，含区域截图、全屏截图、打开图片和剪贴板贴图"></td>
    <td width="50%"><img src="docs/images/workbench/home-dark.png" alt="深色截图工作台"></td>
  </tr>
  <tr>
    <td><img src="docs/images/workbench/tools-light.png" alt="画笔粗细、范围与实时预览"></td>
    <td><img src="docs/images/workbench/ocr-dark.png" alt="Tesseract 正在运行，设置页显示后台控制和三个本地引擎"></td>
  </tr>
</table>

常规设置和标注参数点击「保存更改」后写入 [config.toml](docs/config.example.toml)。安装或卸载内置引擎会立即操作磁盘。移除自定义引擎配置需保存后生效，外部程序和文件会保留。

## 命令与快捷键

```sh
babry                       # 智能选区
babry --screen              # 全屏截图并编辑
babry --nudge shrink down 20 # 从当前选区或长图底部裁掉 20 像素
babry --edit image.png      # 标注已有图片
babry --pin-clipboard       # 把剪贴板里的图片或文字贴到桌面
babry --settings            # 管理主题、保存位置、工具、OCR 与翻译
babry --list-outputs        # 列出显示器
babry --list-themes         # 列出已安装的主题包（JSON）
babry --output DP-1 --screen
```

使用 niri 时，可把下面三行快捷键放进已有的 `binds` 块。

```kdl
Mod+Shift+S { spawn "babry"; }
Mod+Shift+F { spawn "babry" "--screen"; }
Mod+Shift+V { spawn "babry" "--pin-clipboard"; }
```

[Hyprland 快捷键](docs/guide.md#合成器快捷键配置) · [保存目录](docs/guide.md#图片保存目录) · [编辑与贴图操作](docs/guide.md#交互方式) · [工作台指南](ui/console/README.md)

## 参与开发

Babry 使用 Rust。原生编辑器负责捕获、智能选区和标注，图形工作台按需启动。详见 [源码结构、渲染流程与回归测试](docs/development.md) 及 [主题与 UI 外挂协议](docs/theme-protocol.md)。

遇到问题时，请在 [Issues](https://github.com/kregonia/babry/issues) 附上 `babry --version`、桌面环境、显示器缩放和复现步骤。选区误判可以用 `babry --debug-selection screenshot.png /tmp/babry-cv` 导出候选框。分享诊断图片前请先检查隐私内容。

[官方网站](https://babry.kregonia.shop) · [Apache License 2.0](LICENSE) · [版本记录](https://github.com/kregonia/babry/releases)
