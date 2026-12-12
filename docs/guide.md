# Babry 使用指南

[项目首页](../README.md) · [安装](#快速开始) · [选区与编辑](#交互方式) · [多显示器](#合成器与多显示器) · [快捷键](#合成器快捷键配置) · [开发与测试](development.md)

## 截图工作台

打开应用菜单中的 **Babry 截图** 或运行 `babry --gui`，可以截取区域或全屏、打开图片、将剪贴板内容贴到桌面。直接运行 `babry` 会进入选区。首次启动工作台或后台会检查桌面入口和图标。需要手动刷新时，可执行 `babry --install-desktop`。

用 `babry --settings` 打开设置，调整界面外观、保存路径、窗口边框和各个工具的默认参数。普通设置点击「保存更改」后生效。安装或删除 OCR 引擎会立即操作磁盘。[工作台与 OCR 说明](../gui/README.md) 包含硬件检测、模型大小和后台命令。

## 快速开始

### 1. 安装 Babry

**Linux x86-64 完整版（含工作台）**：从 [v0.6.2 Release](https://github.com/kregonia/babry/releases/tag/v0.6.2) 下载 `babry-amd64-linux-v0.6.2.tar.gz` 和 `SHA256SUMS`，在下载目录运行：

```bash
sha256sum -c --ignore-missing SHA256SUMS &&
tar -xzf babry-amd64-linux-v0.6.2.tar.gz &&
./babry-amd64-linux-v0.6.2/install.sh
~/.local/bin/babry --gui
```

安装器使用 Python 3、systemd 用户会话和 cgroup v2，桌面菜单与 `~/.local/bin/babry` 默认启用内存限额。也可不安装，解压后直接运行 `./babry-amd64-linux-v0.6.2/bin/babry --gui`（不施加硬限额）。只用截图和 CLI 可下载无扩展名的单文件，它**不含** GUI。升级前如有常驻后台，请用旧入口执行 `babry --stop-daemon`，安装后再用新入口启动。

NixOS 用户可以通过现有 flake 直接运行原生版（不含 GPUI 工作台）：

```bash
nix run github:kregonia/babry
```

也可以将仓库添加到系统 flake，并启用 `programs.babry`。模块会安装 Babry，并在图形会话开始时启动用户级 daemon：

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    babry.url = "github:kregonia/babry";
  };

  outputs = { nixpkgs, babry, ... }: {
    nixosConfigurations.my-host = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        babry.nixosModules.default
        {
          programs.babry.enable = true;
        }
      ];
    };
  };
}
```

需要覆盖默认软件包时，可设置 `programs.babry.package`。

仓库提供 `nix develop` 开发环境；Babry 需要 Fontconfig、xkbcommon、Wayland 和 systemd 运行库。

Arch Linux 及其衍生发行版用户可以通过 AUR 安装二进制包 [babry-bin](https://aur.archlinux.org/packages/babry-bin)，无需本地编译 Rust：

```bash
yay -S babry-bin
# 或
paru -S babry-bin
```

如果已配置提供 `babry-bin` 的二进制软件仓库，也可以使用：

```bash
sudo pacman -S babry-bin
```

`pacman` 不直接从 AUR 安装软件；仅使用 AUR 时，请选择上面的 `yay` 或 `paru` 命令。

<details>
<summary>从源码构建</summary>

安装 Rust 工具链及对应发行版的构建依赖后执行：

```bash
git clone https://github.com/kregonia/babry.git
cd babry
# 首次联网准备两个项目的锁定依赖；已有缓存可跳过
cargo fetch --locked
cargo fetch --locked --manifest-path gui/Cargo.toml
gui/build.sh                 # 离线构建 babry 与 babry-gui
gui/install.sh               # 可选：用户级安装，生成桌面入口
```

仅需原生编辑器时，只构建根项目：`cargo build --offline --locked --release`。

</details>

### 2. 安装运行依赖

图形工作台使用 GPUI 的软件渲染路径，无需 Vulkan 驱动。工作台使用 Fontconfig、libxcb、libxkbcommon-x11；打开文件或选择目录还需要桌面 portal。原生截图编辑器和常驻后台不加载 GPUI。

在 Wayland 上，截图直接通过协议或合成器完成：niri/Hyprland 使用 `zwlr_screencopy`，KDE Plasma 6.8+ 调用 KWin 自带的 `org.kde.KWin.ScreenShot2`，都不需要 `grim`。复制图片需要 `wl-clipboard`；可选的 `notify-send` 用于状态通知。AUR 包已声明 Fontconfig、xkbcommon 和 Wayland 系统库依赖。

Arch Linux：

```bash
yay -S wl-clipboard libnotify
```

### 3. 开始截图

```bash
babry --gui            # 打开截图工作台（完整版）
babry --settings       # 直接打开设置
babry                  # CV 智能区域截图：悬停吸附，单击确认
babry --smart          # 同上，显式使用智能选区
babry --screen         # 截取全屏并直接进入编辑
babry --pin image.png  # 将已有图片作为屏幕贴图
babry --pin-clipboard  # 将剪贴板中的图片或文本直接贴图到桌面（不依赖 Qt）
babry --edit image.png # 在编辑器中打开并重新标注已有图片
babry --output DP-1 --screen # 指定显示器截图
babry --list-outputs   # 列出当前会话的显示器信息
babry --install-desktop # 生成或刷新应用快捷方式 (.desktop) 与图标
babry --help           # 查看完整帮助
```

`--window` 和 `-w` 仍作为兼容别名保留，但现在使用 Babry 自己的 CV 选区，不启动 niri 的交互式选择器；只向 niri IPC 查询窗口矩形和焦点顺序。

### 图片保存目录

未配置时，图片保存到 `XDG_PICTURES_DIR` 环境变量指定的目录，否则使用 `~/Pictures`；没有 `HOME` 时使用当前目录。文件名为 `babry-年月日-时分秒-毫秒.png`。保存、复制和贴图都会先在此目录生成 PNG。复制、贴图和 OCR 优先使用快速无损压缩。显式保存使用均衡压缩，在配置文件的首个表头之前设置 `png_compression = "fast"` 可加快保存，文件通常会更大。可选值为 `fast`、`balanced`（默认）和 `high`。

保存、复制和贴图在确认时固定选区和标注，交给后台线程编码。写入期间会显示进度提示，并暂停重复提交和编辑操作。成功后退出，失败时保留当前编辑内容供重试。OCR 的 PNG 编码也在后台运行，文件和 Unix socket 模式直接写入私有临时文件。

持久设置可写入 `~/.config/babry/config.toml`；设置了 `XDG_CONFIG_HOME` 时，改用 `$XDG_CONFIG_HOME/babry/config.toml`。示例见 [config.example.toml](config.example.toml)：

```toml
save_dir = "~/Pictures/Screenshots"

[gui]
appearance = "system"   # "system" / "light" / "dark"，同时控制工作台与截图编辑工具栏

[niri]
border_width = "auto"   # "auto" 或非负逻辑像素数值（如 0、4、2.5）
include_border = true   # true 默认含完整边框；false 默认纯窗口内容，均可用滚轮切换另一档

[ocr]
# 工具栏 OCR 按钮默认隐藏；配置 command 或 socket 后出现，Babry 本身不内置 OCR 模型。
# command = ["tesseract", "{image}", "stdout", "-l", "chi_sim+eng", "--psm", "6"]
# socket = "/run/user/1000/babry-ocr.sock"
# input = "file"        # "file"（默认，支持 {image} 或追加临时 PNG） / "stdin"
# format = "auto"       # "auto"（默认，优先尝试 JSON） / "json" / "text"
# timeout_ms = 3000  # 单次 OCR 请求总超时（毫秒）
# background = true  # 默认常驻，可在「OCR 识别」页杀死或启动当前引擎
# 自定义后台示例，识别命令 command 或 socket 仍需单独设置
# start_command = "systemctl --user start my-ocr.service"
# kill_command = "systemctl --user stop my-ocr.service"
# status_command = "systemctl --user is-active --quiet my-ocr.service"
# after_copy = "keep"   # "keep"（复制后保留可选文本） / "close"

# 各工具独立像素范围与默认值（支持 rectangle/square/circle/line/arrow/shape/pen/text/number/mosaic/blur/eraser/highlighter）：
# [tools.eraser]
# min = 4
# max = 160
# default = 24
```

单次指定或通过环境变量覆盖：

```bash
babry --save-dir ~/Pictures/Work
babry --screen --save-dir "/mnt/data/我的截图"
babry --standalone --output DP-1 --save-dir ./screenshots
BABRY_SAVE_DIR=~/Pictures/Babry babry
```

优先级为 **`--save-dir` → `BABRY_SAVE_DIR` → 配置文件 `save_dir` → `XDG_PICTURES_DIR` → `~/Pictures`**。配置值支持 `~/`、`$HOME/`、`${HOME}/`；配置中的相对路径以配置文件所在目录为基准，命令行和环境变量中的相对路径以本次调用的工作目录为基准。目录只在实际导出时创建；创建或写入失败会报告错误并保留编辑窗口。

后台模式每次截图由调用端重新读取配置并传递保存目录，修改配置无需重启后台，临时 `--save-dir` 不会改变后续截图的默认目录。截图命令本身不写配置；在图形设置中明确保存才会创建或更新文件。

### OCR 后台

选好内置引擎后，Babry 默认在后台加载并复用当前模型。在设置的「OCR 识别」页点击「杀死」会结束该进程并记住关闭状态。点击「启动」恢复常驻。大型模型首次加载可能超过默认的 3 秒识别超时，请等到状态变为「运行中」再试。自定义服务的启停命令见 [后台运行](../gui/README.md#后台运行)。

### 常驻后台加速唤起

在图形会话中先启动一次后台：

```bash
babry --daemon
```

该命令在前台运行，可由合成器管理，并会在状态栏注册 **Babry 托盘小图标**（StatusNotifierItem，左键直接发起区域截图，右键菜单支持区域/全屏截图、剪贴板贴图、打开工作台、偏好设置与退出后台）以及自动确保系统应用快捷方式就绪。后台启动后，原有的 `babry`、`babry --screen` 和 `--output NAME` 截图命令会通过当前 Wayland 会话的 Unix socket 唤起它，无需修改截图快捷键。每次请求都会获取新截图；已有截图正在选择或编辑时，重复请求会提示忙碌，不覆盖当前内容。保存、复制、贴图、取消或关闭编辑窗口后，后台释放该次截图、标注历史和 CV 候选，继续等待。Pin 仍运行在独立进程中。

```bash
babry --daemon-status          # 查看当前会话的后台状态
babry --stop-daemon            # 退出后台（同时关闭尚未完成的编辑窗口）
babry --standalone             # 本次跳过后台，截图结束后退出
babry --standalone --screen    # 独立全屏截图，可继续组合 --output
```

后台未运行时，普通截图命令自动按独立模式执行，不强制常驻。后台模式下，命令返回表示截图请求已接收；后续截图失败通过通知和后台 stderr 报告。

niri 可在配置顶层加入：

```kdl
spawn-at-startup "babry" "--daemon"
```

Hyprland 可加入：

```ini
exec-once = babry --daemon
```

常驻后台只监听 Unix socket；截图编辑会话按请求启动并在保存/取消后退出，因此不会在空闲状态初始化 Wayland surface、字体或绘图缓冲区。

## 交互方式

### 选区阶段

1. 移动鼠标：从已缓存的候选中选择边界可靠的区域，微小移动保持当前框。
2. 滚轮向上：扩大到父区域；向下：缩小到鼠标所在的子区域。
3. 单击：确认当前候选，包括滚轮选择的层级，进入编辑阶段。
4. 按住拖动：移动超过 3px 后切换为手动框选；松开后确认区域。
5. 确认选区后，拖动边框或角点微调大小；选区阶段拖动始终进入手动框选，避免智能候选边缘抢走操作。
6. `Esc`：取消截图。

每次截图只在后台分析一次。分析期间可以先吸附到 niri 窗口，也可以直接拖动框选。分析完成后会根据最近一次鼠标移动更新悬停目标，已确认的选区不受影响。

分析分两层：

1. **整屏**：按最长边缩到 800px，统计连续边缘线和纯色连通域，保留桌面、面板和跨窗口的大区域。
2. **每个窗口**：以合成器给出的窗口矩形为边界，按窗口自身尺寸重新缩放到最长边 768px。同一个 60px 按钮在整屏分析里可能只剩 18px，在窗口分析里仍有 35px，因此按钮、输入框、列表行才能成为候选。

窗口内额外用相邻长分隔线生成整宽行和整高列，覆盖工具栏、列表行、侧栏和分栏；贴着窗口边框的区域也把边框当作真实边缘。焦点窗口作为首帧默认选区，悬停其他窗口时再选择该窗口内的具体控件。

niri 26.04 的 IPC 不返回平铺窗口的 `tile_pos_in_workspace_view`（只有浮动窗口和新版 niri 才返回）。Babry 会结合 niri 配置中的 `gaps` / `focus-ring` 宽度（以及 `border { on; }` 的 IPC 内偏移），用列/行索引、`tile_size` 和居中设置重建可见几何。各列都能放下时默认从左侧间距开始排列，支持 `center-focused-column "always"` 与 `always-center-single-column`。无法确定滚动偏移时以焦点列为锚点，再在整屏定位后回到原图以 1px 分辨率联合对齐窗口内容与边框；可用 `[niri]` 配置项选择默认“含完整边框”或“纯窗口内容”，并在选区阶段通过滚轮在两者之间切换。新版 niri 返回精确位置时直接使用。

密集表格可能产生大量候选。精修前，Babry 将每个分析区域分成 8×8 格，按格轮流保留小控件。合并后优先保留合成器提供的窗口，包括焦点窗口、边框和内容区，再用剩余名额保留控件，通常最多保留 768 个候选。相同跨度的边缘只需测量一次。

### 编辑阶段

- **默认状态**：确认选区或使用 `--screen` 后，标注工具均不选中，拖动选区内部整体平移。
- **工具切换**：点击工具启用对应标注；再次点击同一工具取消选择并恢复选区移动。工具栏没有额外的“编辑”“移动”按钮。
- **调整大小**：四个角点和四条边始终可以拖动调整选区，任何工具状态均有效；悬停显示横向、纵向或对角缩放光标。
- **移动工具栏**：按住最左侧点阵并拖动，只改变工具栏位置，不改变选区或当前工具。
- **形状**：矩形右侧下拉可切换矩形、圆形和方形；圆形/方形保持像素宽高一致。
- **粗细**：各标注工具独立记忆当前像素值；默认图形/画笔/马赛克/橡皮擦为 1～64px（默认 4px）、文字/数字为 12～72px（默认 24px），可在配置文件 `[tools.*]` 中为每个工具自定义 `min`、`max` 与 `default`（支持 1～1024px，高斯模糊还可用 `strength_min` / `strength_max` / `strength_default` 调整模糊度范围）。选用画笔、荧光笔、马赛克/模糊或橡皮擦时，选区内的指针变成黑白双层圆环，直径与实际落笔宽度一致。
- **数字标注**：点击选区添加圈 1、圈 2……；撤销和重做同步恢复编号。
- **橡皮擦**：沿笔迹还原原截图像素，擦除也支持撤销/重做。
- **隐私效果**：马赛克右侧下拉可切换高斯模糊。
- **直线和箭头**：在形状菜单中选择；按住 `Shift` 吸附到 45° 的整数倍。
- **移动标注**：不选工具时按住已有的图形、线条、文字、序号或笔迹拖动即可平移，空白处拖动仍移动选区；移动可撤销/重做。橡皮擦和马赛克/模糊不参与选择。
- **旋转和缩放标注**：点中标注后出现选中框，拖四角以中心等比缩放（线宽不变，文字和序号字号随之缩放），拖顶部圆形手柄旋转，按住 `Shift` 吸附 15°；可撤销/重做，`Esc` 取消选中。
- **长截图**：点击工具栏的长截图按钮开始，按钮变为停止。编辑器和工具栏保持在原处，选区外侧显示边框和进度，选区内的滚轮和键盘交给下方窗口，照常向下滚动页面；再次点击按钮停止。拼接结果放在原选区的位置和大小里，滚轮上下翻页，选区外仍是原截图的遮罩，可以继续用工具栏标注、保存、复制或贴图。吸顶标题栏和底部固定栏只保留一份；连续两帧对不上时会提示“滚动过快”，往回滚一点即可接上。只支持向下滚动，结果最高 40000 px。启用内存限额时，开始采集前会按剩余预算和选区宽度降低上限。达到上限会自动结束并保留已拼接的内容。若剩余预算不足以开始，请缩小选区或关闭部分贴图。
- **OCR（按配置显示）**：在设置页启用识别引擎，或在配置文件设置 `[ocr]` 的 `command` 或 `socket` 后，工具栏自动出现 OCR 按钮（未配置或 `enabled = false` 时默认隐藏）。点击后会把当前选区与已标注内容导出为临时 PNG（或经 `stdin` / Unix socket 发送）传给外部 OCR 程序：
  - 支持纯文本输出，也支持 `babry-ocr/v1` JSON（`{"text": "...", "blocks": [{"text": "...", "box": [x, y, w, h], "confidence": 0.98}]}`）；
  - 识别完成后自动复制全文，默认显示可选文本面板。拖动可跨行选字，按住 Shift 点击可扩展选择。按 Ctrl+C 或点复制按钮复制选中内容，Ctrl+A 全选。滚轮可浏览长文本，Esc 关闭面板。
  - 默认尝试合并同一行的碎片和句中的断行。若结果有变化，可关闭「合并断行」查看原始换行，再点「复制全部」复制原文。显示时的自动折行不会写入剪贴板。设置 `after_copy = "close"` 可在自动复制成功后直接退出。
  - 若需使用本地 Unix Socket 常驻服务，协议为：客户端写入一行 UTF-8 JSON，例如 `{"version":1,"image_path":"/run/user/1000/babry-ocr-example.png","width":320,"height":180}`，随后关闭写半部。服务端读取该路径的临时 PNG，返回 UTF-8 纯文本或 `babry-ocr/v1` JSON 并关闭连接。请求结束时临时文件会被删除。
- **预留功能**：折线、录屏、翻译尚未实现，不显示在工具栏。
- **文字**：选择 `字` 工具，在选区内点击即可原位输入。
- **确认文字**：点击画布外、切换工具或按 `Ctrl+Enter`。
- **取消文字**：`Esc` 放弃正在输入的文字；不在输入时，`Esc` 依次关闭菜单、取消当前绘制、取消选中工具，最后关闭截图。
- **颜色选择**　点击快捷色直接换色，或点击彩色圆环展开 32 色色板。在「自定义」中拖动色相滑条和明暗区域。当前编辑会话在「最近使用」中保留实际落笔的最近 7 种颜色。
- **精确输入**　点击色值框输入 3 位或 6 位 HEX，点击右侧图标复制色值。不透明度可以拖动或输入 0–100 的百分数。按 Enter 确认，Esc 取消编辑。换色保留当前不透明度，正在输入的文字会同步更新。
- **吸管**　点击面板右上角的吸管后，在截图或已有标注上单击取色。取色时会隐藏工具栏，Esc 返回面板。
- **笔迹预览**　宽屏下可在参数行选择预设粗细或字号，右侧显示颜色和粗细示意。窄屏下工具与色板会换行。
- **历史**：`Ctrl+Z` 撤销，`Ctrl+Shift+Z` 或 `Ctrl+Y` 重做。
- **导出**：`Ctrl+S` 保存，`Ctrl+C` 复制，工具栏上的图钉用于贴图。

### 贴图阶段

通过工具栏的贴图按钮、`babry --pin <图片>` 或 `babry --pin-clipboard`（读取剪贴板中的图片、`file://` 图片文件或纯文本/HTML，无需 Qt），Babry 会以置顶无装饰窗口显示贴图，并沿边缘绘有 **1px 中性灰细边框**（Wayland 使用独立 1px `wl_subsurface` 边框，任意缩放下保持 1px 清晰且不修改原图）。贴图支持以下操作：

- 左键拖动：移动贴图
- 拖动四边或四角：调整贴图尺寸（最小 64px）
- 滚轮或 `+` / `-` / `0`：以中心为锚点缩放或还原 1:1 尺寸
- `a` / `d`（或 `←` / `→` / `r`）：逆/顺时针旋转 90°（复制、保存、重编辑均保留旋转角度）
- `c` / `Ctrl+C`：复制当前图片到剪贴板
- `s` / `Ctrl+S`：快速保存到配置目录；`Shift+S` 或右键菜单「另存为…」弹出保存对话框（`zenity` 或 `kdialog`）
- `e` / `Enter` 或右键菜单「编辑」：启动 `babry --edit` 重新进入完整编辑器标注，并支持再度保存、复制或贴图
- 左键双击、`q` 或 `Esc`：关闭贴图（右键先打开菜单；`Esc` 优先收起菜单，关闭贴图不删除原图片，剪贴板生成的临时贴图自动清理）

## 合成器与多显示器

Babry 会根据 `XDG_CURRENT_DESKTOP` 与合成器环境变量（`NIRI_SOCKET`、`HYPRLAND_INSTANCE_SIGNATURE`、`KDE_FULL_SESSION`）选择 niri、Hyprland 或 KDE Plasma 6.8+，读取每个显示器的名称、逻辑位置、逻辑尺寸和缩放比例。

```bash
babry --list-outputs
babry --output DP-1 --screen
babry --output DP-1 --pin image.png
```

`--output NAME` 可以与截图或贴图命令组合。显示器名称、逻辑位置和尺寸通过 Wayland `wl_output`/`xdg_output` 读取，分数缩放由当前 mode 的物理尺寸除以逻辑尺寸推导；焦点显示器通过 niri/Hyprland 的 IPC socket 或 KWin 的 `org.kde.KWin.activeOutputName()` 查询。默认只截取焦点显示器：niri/Hyprland 使用 `zwlr_screencopy` 把像素直接写入共享内存，KDE 调用 KWin 的 `org.kde.KWin.ScreenShot2` D-Bus 接口（返回原始像素，不经过 XDG Portal；Plasma 6.8 起无需额外桌面文件声明）。编辑覆盖层绑定到被截取的显示器。无法获取焦点时使用第一个启用的显示器；指定不存在的显示器会报错。

当前截图按指定显示器单独捕获，贴图初始尺寸也按目标显示器的逻辑尺寸和缩放计算。跨显示器拖动、把同一张贴图动态迁移到另一块输出，以及不同输出间的实时 layer-shell 重绑定仍在完善中。

### X11

在 X11 会话中（`XDG_SESSION_TYPE=x11`，或没有 `WAYLAND_DISPLAY` 但有 `DISPLAY`）Babry 自动切换到 X11 后端，不需要额外依赖：

- 显示器来自 RandR 1.5，截图使用 MIT-SHM 直接写入共享内存（不可用时退回 GetImage）。X11 没有逐显示器缩放，逻辑尺寸等于物理尺寸。
- 编辑器是覆盖整个显示器的 override-redirect 窗口。支持 MIT-SHM 时，画笔和长图使用局部刷新。其他情况下使用整帧合成。
- 长截图期间隐藏全屏窗口，只把工具栏、进度和边框放在选区外的小窗口里，选区内的输入直接到达下方窗口。
- 复制由一个独立的 `babry --x11-clipboard` 进程持有 CLIPBOARD 并提供 `image/png`（大图用 INCR 分块），其他程序复制新内容后它自动退出，不需要 `xclip`。
- 当前限制：没有窗口级智能选区（只用 CV）；文字工具不支持 XIM 输入法，只能直接输入键盘字符。

### KDE Plasma 6.8+

- 截图走 KWin 自带的 `org.kde.KWin.ScreenShot2`（Spectacle 同款），像素经 pipe 直接读入共享内存。
- 编辑器使用 layer-shell 覆盖桌面和面板，不出现在任务栏或 Alt+Tab 中。中文输入期间临时切换到 Top 层，让 KWin 的输入法候选窗和状态提示显示在编辑器上方，结束输入后恢复 Overlay 层。
- Plasma 6.8 之前的 ScreenShot2 需要桌面文件声明 `X-KDE-DBUS-Restricted-Interfaces`，Babry 暂不支持这些版本。
- KWin 在锁屏/熄屏期间返回黑帧，属安全行为，与 XDG Portal 一致。

## 合成器快捷键配置

编辑器和贴图都是 layer-shell 表面，不需要窗口规则。在 niri 中推荐配置：

```kdl
binds {
    Mod+Shift+S { spawn "babry"; }
    Mod+Shift+F { spawn "babry" "--screen"; }
    Mod+Shift+V { spawn "babry" "--pin-clipboard"; }
}
```

在 Hyprland 中可配置：

```ini
bind = SUPER SHIFT, S, exec, babry
bind = SUPER SHIFT, F, exec, babry --screen
bind = SUPER SHIFT, V, exec, babry --pin-clipboard
```

## 字体配置

文字标注会优先使用 `BABRY_FONT` 指定的字体，并尝试系统中文字体。适合中文环境的示例：

```bash
export BABRY_FONT=/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc
export BABRY_FONT_INDEX=0
babry
```

TrueType Collection（`.ttc`）可以通过 `BABRY_FONT_INDEX` 选择字体索引。输入阶段和导出阶段使用同一字体来源，减少“输入时一种字体、保存后另一种字体”的偏差。

## 当前边界

- CV 识别不到明确边界时会回退到全屏，仍可拖动鼠标精确框选。
- 编辑器和贴图需要合成器支持 `wp_viewporter`；niri、Hyprland 和 KWin 均支持。
- 输入法预编辑依赖合成器转发 `text-input-v3`；不支持时仍可直接键入。
- 跨显示器拖动 Pin、贴图持久化尚未实现；长截图暂不支持向上或横向滚动。
- 需要文字识别时，在设置页按需下载引擎，或按上述 `[ocr]` 配置接入本地 CLI 或 Unix Socket 服务。
- X11 下文字工具不支持输入法，没有窗口级智能选区。
