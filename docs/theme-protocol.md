# Babry 主题与 UI 外挂协议说明（v1）

Babry 将核心截图/标注/IPC 引擎与图形界面解耦。只要符合协议规范，任何语言编写的截图原生 HUD 动态库（`.so`）和独立控制台可执行程序，都可以在不重新编译 `babry` 主程序的前提下替换默认 UI。

## 1. 主题包目录结构与发现优先级

主题按目录放在以下搜索路径中（优先级从高到低，首个匹配主题 ID 的目录生效）：

1. `$BABRY_THEME_DIR`（冒号分隔的自定义目录列表）
2. `$XDG_CONFIG_HOME/babry/themes/<theme-id>/`（默认 `~/.config/babry/themes/<theme-id>/`）
3. `$XDG_DATA_HOME/babry/themes/<theme-id>/`（默认 `~/.local/share/babry/themes/<theme-id>/`）
4. `<babry 所在目录>/themes/<theme-id>/`
5. `<babry 上级目录>/themes/<theme-id>/` 与 `<babry 上级目录>/share/babry/themes/<theme-id>/`
6. `/usr/local/share/babry/themes/<theme-id>/`、`/usr/share/babry/themes/<theme-id>/`、`/usr/lib/babry/themes/<theme-id>/`

> 安全约束：`<theme-id>` 不能包含 `/`、`\`、`..`、NUL、空白或控制字符。

一个主题目录可以只提供截图 HUD（`libbabry_hud.so`），也可以同时提供独立的控制工作台可执行文件：

```text
my-theme/
├── theme.toml        # 可选元数据清单
├── libbabry_hud.so   # 可选：截图原生 HUD C-ABI 动态库
└── console           # 可选：独立控制台可执行文件（需可执行权限）
```

### `theme.toml` 格式（可选）

```toml
name = "极简锐利"
description = "无阴影直角高对比工具栏"
hud = "libbabry_hud.so"   # 默认 "libbabry_hud.so"
console = "console"       # 默认依次探测 console / babry-console / babry-gui
```

- **仅提供 HUD `.so`**：若第三方主题未提供 `console`，Babry 会在启动 `--gui` / `--settings` 时自动回退到 `"default"` 主题的控制工作台。
- **配置项**：在 `~/.config/babry/config.toml` 的 `[gui]` 下设置 `theme = "<theme-id>"`（默认为 `"default"`）。
- **工作台下拉菜单规则**：当系统中可用主题数 `< 2`（即仅有默认的 1 个主题）时，控制台「常规设置 -> 外观与存储」中不显示主题切换下拉菜单；安装第 2 个及以上主题后自动显示。

---

## 2. 截图原生 HUD C-ABI 协议（`BabryHudV1`）

C-ABI 定义位于 [protocols/hud/src/lib.rs](../protocols/hud/src/lib.rs)，参考实现见默认主题 [themes/default/hud](../themes/default/hud/src/lib.rs) / [themes/default/plugin](../themes/default/plugin/src/lib.rs)，官方备选 0px 全功能主题 [themes/snipaste](../themes/snipaste/README.md)，以及无圆角无模糊的最小示例 [samples/themes/sharp](../samples/themes/sharp/README.md)。

### 入口符号

动态库必须导出无名称修饰（`extern "C"`）符号：

```c
const BabryHudV1 *babry_hud_v1(void);
```

宿主校验：
- 返回指针非空；
- `abi_version == 1`（`BABRY_HUD_ABI_VERSION`）。

### 核心职责与无预设风格原则

Babry 核心**不规定圆角、颜色、间距、阴影或材质**。插件通过虚表完全自主决定 UI 的外观与布局：

- **元能力查询**：
  - `shadow_margin() -> f32`：向面板四周外扩的透明逻辑像素边距；无阴影主题可返回 `0.0`。
  - `needs_backdrop() -> bool`：插件是否需要读取背景截图像素（如磨砂玻璃模糊）；不透明主题返回 `false`，宿主会跳过背景采样。
  - `selection_border(dark) -> HudRgba`、`handle_boxes(selection, out_four)`：决定选区边框颜色及四角手柄的位置与尺寸。
- **布局与命中**：
  - `toolbar_bounds`、`menu_bounds`、`label_box`、`selection_label_box`、`banner_box`、`error_box`
  - `hit_test`（返回 `HudActionC`，将工具、形状、特效、颜色、选色器控件、预设、撤销重做、OCR、长截图、贴图、保存、复制、取消等映射给宿主逻辑）
  - `slider_value`、`adjust_color`、`tooltip_query`
  - `context_menu_size`、`context_item_box`、`context_hit`（贴图右键菜单）
- **像素光栅化**：
  - `draw_panel`、`draw_handle`、`draw_label`、`draw_notice`、`draw_tooltip`、`draw_context_menu`、`draw_toolbar`、`draw_menu`
  - 宿主传入预乘 RGBA8888 `HudCanvasC`（含输出缩放与平移变换）、只读 `HudStateC`、可选 `HudBackdropC` 以及遵循用户 `[font]` 中英文配置的矢量字体回调 `HudFontApiC`（`measure` + `outline` 路径命令回调）。

### 效果状态编码与强度复用（ABI v1 兼容）

为在不破坏 `BabryHudV1` ABI v1 结构体尺寸与字段偏移的前提下支持马赛克 / 高斯模糊多形态绘制与独立强度调节，`protocols/hud` 约定以下位编码与字段复用规则：

- **`HudStateC::effect: u8`**：
  - `bit 0`（效果类型）：`0 = HUD_EFFECT_MOSAIC`（马赛克），`1 = HUD_EFFECT_BLUR`（高斯模糊）
  - `bits 4..=6`（绘制形态）：`0 = HUD_EFFECT_SHAPE_BRUSH`（画笔），`1 = HUD_EFFECT_SHAPE_RECT`（矩形），`2 = HUD_EFFECT_SHAPE_SQUARE`（方形），`3 = HUD_EFFECT_SHAPE_CIRCLE`（圆形），`4 = HUD_EFFECT_SHAPE_ELLIPSE`（椭圆）
  - `HUD_EFFECT_KEEP_MENU`（`0x80`，位于 `HUD_ACTION_EFFECT.u32_arg` 第 7 位）：仅切换效果类型并保持 `HUD_MENU_EFFECTS` 下拉菜单打开；清零时选中形态并关闭菜单。
  - 辅助函数：`hud_effect_pack(blur, shape)`、`hud_effect_is_blur(effect)`、`hud_effect_shape(effect)`。
- **`HudStateC::blur_strength_range` 与 `HudStateC::strength`**：按当前活跃效果动态承载马赛克块大小范围/值（`[tools.mosaic_strength]`）或高斯模糊强度范围/值（`[tools.blur_strength]`）。
- **`HUD_ACTION_STRENGTH` / `HUD_ACTION_STRENGTH_NUMBER` / `HUD_ACTION_PRESET`**：画笔模式可同时提供粗细与强度滑块；形状模式下参数行直接绑定强度滑块与预设（`number_input_active == 2`）。

### 二级浮层（OCR + 翻译双栏浮层）复用约定

宿主绘制的左侧 OCR 原文面板、中间连接箭头、右侧翻译面板以及语言选择下拉菜单均复用 `BabryHudV1::draw_panel` 绘制，在不改动 ABI v1 结构体与函数签名的前提下自动适配主题风格：

- `!needs_backdrop()`（如 Snipaste 经典主题）自动启用 `0px` 锐利直角、不透明灰蓝灰控件背景与 `1px` 钢灰边框，加载指示器同步切换为直角方块。
- Snipaste 经典等直角主题的强调色复用 `selection_border(dark)`。默认深色主题的控件和连接箭头使用选区蓝色，识别与翻译面板的标题图标使用绿色。
- 新版默认 HUD 动态库额外导出配色标记 `babry_default_graphite_v1`。宿主仅在加载 ID 为 `default` 的插件时检查该符号是否存在，使宿主绘制的深色浮层与插件配色一致。旧版默认插件沿用原有浮层配色，第三方插件无需提供该标记。内置默认 HUD 使用新版配色。
- 翻译执行与语言协议详见 [翻译插件协议（`babry-translate/v1`）](translate-protocol.md)。

---

## 3. 外部控制工作台进程协议

任何语言/GUI 框架编写的可执行程序都可以作为主题的 `console` 挂件：

1. **启动参数与环境变量**：
   - `babry --gui` 不带参数启动 `console`；`babry --settings` 传入 `--settings`。
   - 宿主通过环境变量注入：
     - `BABRY_EXE`：`babry` 主程序路径
     - `BABRY_THEME_ID`：当前配置选中的主题 ID
2. **数据与命令交互**：
   - 读取/查询可用主题列表：`"$BABRY_EXE" --list-themes`（输出 JSON 数组，包含 `id`、`name`、`description`、`hud_lib`、`console_bin`、`builtin`）。
   - 执行截图/贴图/编辑：`"$BABRY_EXE" --region`、`--screen`、`--pin-clipboard`、`--edit <path>` 等（建议附带 `BABRY_PANEL_HANDOFF=1` 并在释放面板锁后 `exec`）。
   - 读写配置：编辑 `$XDG_CONFIG_HOME/babry/config.toml`（或 `~/.config/babry/config.toml`）中的 `[gui]`、`[gui.ocr]`、`[gui.translate]`、`[font]`、`[niri]`、`[ocr]`、`[translate]`、`[tools]`，切勿破坏未知键或已有配置结构。翻译识别须受 `[ocr]` 启用状态门控（参见 [翻译插件协议](translate-protocol.md)）。
   - 前台互斥与切页协议：遵循 `src/ipc/presentation.rs` 定义的 `presentation.lock` 与 `gui.sock` 单字节指令（`'H'` 首页、`'S'` 设置页、`'Y'` 让位给截图，回复 `'+'` / `'-'`）。

> 官方内置主题（`default` 与 `snipaste`）通过软链接共享同一个 `babry-gui` 二进制（`themes/<id>/console -> ../../babry-gui`），并按 `BABRY_THEME_ID` 在运行时动态切换圆角/配色皮肤以节省约 16 MB 体积；第三方主题仍可自由提供任意语言/框架编写的独立控制台可执行文件。
