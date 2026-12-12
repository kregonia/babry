# Babry 开发指南

[项目首页](../README.md) · [安装与操作](guide.md) · [工作台](../gui/README.md)

## 技术路线

```text
Wayland 桌面
    │  zwlr_screencopy（niri/Hyprland）或 KWin ScreenShot2（KDE Plasma 6.8+）
    ▼
memfd 共享内存截图 ──────────────┐  唯一的整屏像素副本
    │                            │
    ├─ 后台线程：智能选区分析     │
    ▼                            ▼
layer-shell 主表面直接显示截图  导出时按 64 行条带合成标注
    │                            │
    ├─ 子表面：遮罩、边框、手柄（1×1 纯色缓冲区 + 视口拉伸）
    ├─ 子表面：工具栏、菜单、尺寸标签（小块双缓冲）
    └─ 子表面：约 256 物理像素见方的标注瓦片（按需分配，空闲页归还）
                                 │
                                 ▼
                     PNG 保存 / 剪贴板 / 贴图进程
```

指针移动只改变子表面的位置和视口尺寸，不重绘整帧，合成器也不重新上传整张截图。界面以输出的物理分辨率绘制，分数缩放下文字和图标保持清晰。标注历史只保存矢量命令；显示瓦片和导出使用同一套 tiny-skia 绘制，马赛克、模糊和橡皮擦按历史顺序作用于“原图 + 之前的标注”。

智能选区的层级标签与滚轮共用同一条候选路径。Wayland 的 `SnapMotion` 通过合成器帧回调在 110 毫秒内调整四角手柄的视口和标签位置。边框、遮罩、命中判断和导出始终使用目标矩形。拖动、键盘微调和确认会终止过渡。静止后不再请求动画帧。

Wayland 编辑器取得键盘焦点后，在当前会话的私有目录绑定 `nudge.sock`。收到 `--nudge` 数据报后，编辑器和方向键共用 `Core::nudge`，按物理像素更新选区并回复结果。客户端最多等待 500 毫秒接收回复，不通过后台启动新窗口。

长截图把每行分为最多 64 段。首先根据不重复的行特征确定偏移，复核重叠区的亮度和颜色后才追加。重复内容或渲染差异使定位不明确时，再比较静止、向下和回滚的匹配误差。局部动画、细滚动条或回滚不应追加新行。无法匹配的帧不会替换上一个成功的参照帧。连续至少三帧、持续 400 毫秒仍未接上才显示回滚提示，恢复匹配即清除。取帧目标间隔为滚动时 33 毫秒，空闲时 80 毫秒。

长截图线程在成功追加内容后，从 RGB 条带和固定页尾采样生成不超过 288 × 768 的缩略图。只保留最新一帧预览。采集中的 `selection` 始终指屏幕取帧区域。上下裁剪边界按长图行号单独保存，未固定的下边界会随拼接增长。拖动手柄时暂缓替换缩略图，松手后再取最新预览。停止后用 `window` 表示画布在屏幕上的位置，`view` 表示滚动偏移，`selection` 表示原图中保留的范围。裁剪不改写像素或标注坐标。

长图编辑时，Wayland 的两块缓冲区分别保留上次绘制的静态背景。滚动时只重绘可见页面、工具栏、菜单及其之前占用的范围。首次使用缓冲区、输入文字或显示提示横幅等情况会回退到整帧绘制。撤销和重做时，标注位置相对于长图左上角计算。

### 项目结构

```text
src/
├── cli.rs              # 命令解析与帮助文本
├── clip_pin.rs         # 剪贴板读取（Wayland/X11）、无 Qt 文本卡片渲染与多格式图片加载
├── compositor.rs       # 合成器检测、输出元数据与窗口锚点
├── config.rs           # 保存目录配置、路径展开与导出文件名
├── nudge.rs            # 选区微调命令、边界计算和会话通信
├── daemon.rs           # 会话 Unix socket、实例锁和后台子进程
├── desktop.rs          # .desktop 应用快捷方式与矢量图标自动生成
├── editor.rs           # 编辑器状态机：选区、工具、文字输入法、快捷键、导出
├── export.rs           # 条带合成与流式 PNG 编码
├── font.rs             # 按需 mmap 字体与 ttf-parser 轮廓
├── kde.rs              # 按需加载 sd-bus 的 KWin ScreenShot2
├── longshot.rs         # 滚动取帧、预览更新和中断提示
├── marks.rs            # 标注命令与 tiny-skia 光栅化
├── native_icons.rs     # 工具栏 SVG 图标几何
├── native_pin.rs       # layer-shell 贴图
├── native_ui.rs        # 工具栏、菜单、提示条与磨砂玻璃绘制
├── native_ui/overview.rs  # 长截图侧边预览、裁剪手柄的绘制与命中
├── ocr.rs              # 外部 OCR 协议（子进程 CLI / Unix socket 与 JSON/纯文本解析）
├── ocr_worker.rs       # 内置与自定义 OCR 进程的状态与启停
├── pixels.rs           # 普通内存 RGBA 像素
├── scene.rs            # 子表面场景、纯色平面与标注瓦片
├── screencopy.rs       # zwlr_screencopy 捕获到 memfd
├── shm_image.rs        # memfd 共享内存图像
├── smart_select.rs     # 智能选区检测与层级切换
├── smart_select/content.rs  # 多行文字分组、卡片内图像与表格边界
├── stitch.rs           # 重叠区域匹配、条带拼接和缩略图采样
├── tray.rs             # 后台状态栏 StatusNotifierItem 托盘图标与菜单
├── core/               # 像素几何与撤销/重做历史
├── lib.rs              # 库模块导出
└── main.rs             # 命令分发、截图会话与后台
```

## 开发者

原生编辑器使用根目录的 `Cargo.toml`；工作台位于 `gui/`，有独立的 manifest 和锁文件。常用验证命令：

```bash
cargo fmt --all --check
cargo fmt --manifest-path gui/Cargo.toml --check
python3 -B -m unittest discover -s gui/ocr
cargo test --offline --locked --all-targets
cargo clippy --offline --locked --all-targets -- -D warnings
CARGO_TARGET_DIR="$PWD/target" cargo test --offline --locked --manifest-path gui/Cargo.toml --release
gui/build.sh
```

测试覆盖 CLI、保存目录配置、后台协议、memfd 图像的通道规范化与八种输出旋转/翻转、标注图层（橡皮擦顺序、图形内部透明、瓦片与整图渲染的效果一致性）、分数缩放瓦片边界、跨条带的流式 PNG 导出、智能选区的层级切换、窗口种子平移、无位置假设的焦点窗口定位与窗口内小控件检测，以及贴图边缘判定。

### 智能选区回归

`tests/selection_replay.rs` 可在没有桌面会话的环境中运行。它使用隔离 niri 会话的 1920×1080 截图，在两个按钮、导航项、文件夹图标和开关上各取左、中、右三个位置，要求四条边的误差分别不超过 1 个物理像素。测试还检查滚轮能从浮窗按钮逐级扩大到全屏，再逐级回到原选框。

```bash
cargo test --offline --locked --test selection_replay
cargo test --offline --locked --test selection_replay -- --ignored --nocapture
```

同一组测试还会回放两个内容样本。`ghostty-blocks.png` 来自独立终端中脚本打印的三组示例输出，检查缩进、空行和末尾的空提示符。`chrome-cards.png` 来自 Chrome 渲染的本地测试网页，检查代码、段落、插图、表格和父卡片。两张图分别以全屏窗口和带留白的局部窗口运行，覆盖整屏扫描与局部扫描合并后的滚轮路径。

第二条命令单独计时。浮窗截图和两张四窗口密集表格（2560×1440、3840×2160）各预热一次，再测量 9 次候选生成，输出中位数、最大值和候选数量。另测 10,000 个坐标的平均查询耗时。比较改动时应使用同一台机器、同一种构建配置。计时不包含截图、合成器通信或界面渲染。

`--debug-selection` 的候选字段 `layer` 为 0 时表示整屏或平铺窗口，正值表示浮窗。数值越大，指针命中时优先级越高。只在同一次截图内比较这个值。

### Wayland 交互测试

真实 Wayland 回归测试位于 `tests/wayland_editor.rs`，会发送鼠标和按键事件，因此默认忽略。请在专门的 KDE/niri 测试会话中串行执行：

```bash
BABRY_TEST_ARTIFACTS=/tmp/babry-wayland-tests \
  cargo test --test wayland_editor -- --ignored --test-threads=1 --nocapture
```

测试检查长笔画跨瓦片连续性、矩形缩回后无旧轮廓、预览与 PNG 中的标注位置、手动选区、工具菜单、复制 PNG、贴图和 Esc。niri 上另有一项测试用真实 `niri msg` 窗口几何验证首帧选中焦点窗口，并悬停另一个窗口内的小控件后导出对应尺寸。KDE 上还使用 fcitx5 拼音输入，检查候选框可见与中文导出。KWin 可用 `KWIN_DISABLE_UDMABUF_IMPORT=0` 启动以覆盖共享内存 DMA-BUF 导入路径；`BABRY_TEST_BINARY` 可指定旧版二进制验证回归测试确实能够复现故障。

只验证长截图时，安装 Chrome 或 Chromium，给预览框留出屏幕空间，在空白的测试工作区运行下列命令。测试页包含动态吸顶栏和按序号着色的行。测试会检查快滚时是否漏行、故意跳过两屏后能否回滚恢复，以及滚动中和停止后的上下裁剪是否按预期导出。

```bash
cargo build --release --bin babry
BABRY_TEST_BINARY="$PWD/target/release/babry" \
  cargo test --test wayland_editor -- longshot_ --skip x11_ --ignored --test-threads=1 --nocapture
```

### 图标

桌面图标使用 [babry-mark.svg](images/babry-mark.svg)。修改后运行 `gui/render-tray-icons.sh`，将五档透明 PNG 一并提交。脚本依赖 librsvg 提供的 `rsvg-convert`。工作台使用其中的 24 px 版本，托盘同时提供主题图标名和 ARGB 像素数据。

### 启动与内存

设置 `BABRY_TRACE=1` 后，stderr 会输出截图、智能选区和首帧呈现（收到第一次 frame callback）的耗时：

```bash
BABRY_TRACE=1 babry --standalone
```

在 niri、2560×1440、1.25 倍缩放、3 个可见窗口的 Release 构建上实测：截图约 66ms，编辑器首帧在其后约 65ms 呈现，智能选区在后台约 133ms 完成（整屏约 41ms，其余为窗口内分析，随可见窗口数量增长）。进程常驻内存（`/proc/PID/status` 的 VmRSS）在选区阶段约 23MB，峰值约 27MB，其中 14.4MB 是截图共享内存；画了画笔、圆形、马赛克、序号、文字、模糊和橡皮擦后约 28MB。4K 截图本身需要 33MB。这些是单机测量，不同合成器、窗口数量和标注范围会有差异。

### 检查 CV 选区

对已保存的截图运行离线诊断，无需启动 Wayland 截图窗口：

```bash
babry --debug-selection screenshot.png /tmp/babry-cv-debug
```

输出目录包含：

- `candidates.png`：所有保留候选；绿色表示质量评分至少 0.72，红色表示较弱的候选。
- `candidates.json`：矩形、质量评分、是否为窗口种子、是否为焦点窗口以及分析耗时。

如果当前桌面尺寸与图片一致，诊断会读取真实窗口几何并执行与正式截图相同的两层分析；否则只做整屏分析。设置 `BABRY_TRACE_SELECTION=1` 可在 stderr 查看窗口种子。

评分用于启发式排序，不是识别正确率。原图、鼠标位置和期望选区可以一起用于复现误判。

## 参与贡献

欢迎提交 Issue、改进建议和 Pull Request。特别欢迎：

- 不同 Wayland 合成器上的兼容性反馈；
- 中英文、日韩文字体的渲染样例；
- CV 选区误判截图与可复现图片；
- 新标注工具和更顺手的快捷键设计。
