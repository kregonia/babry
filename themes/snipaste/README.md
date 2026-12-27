# Snipaste 经典主题 (`themes/snipaste`)

Babry 官方备选主题，致敬经典 **Snipaste** 桌面截图工具：全程 **0px 无圆角**、经典蓝灰配色与清晰 1px 钢灰边框，**保留 Babry 100% 全部控制台与 OCR 功能**。

## 设计与功能

- **全程 0px 无圆角**：工具栏、参数子栏、下拉菜单、选色器、角点手柄、标签、右键菜单、提示横幅、控制台所有卡片/按钮/选项卡/开关/滑块/单选框/字体搜索框/OCR 进度条均为锐利直角。
- **经典蓝灰配色**：
  - 浅色：纯净白底 `#FFFFFF` / 面板 `#F8F9FA` / 侧栏 `#F2F4F7` / 边框 `#C8CDD4` / 经典天蓝 `#2080F0`
  - 深色：板岩深灰 `#2A2D33` / 面板 `#222428` / 侧栏 `#1E2024` / 边框 `#424750` / 亮蓝强调 `#3B9EFF`
- **完整功能覆盖（零功能删减，直接复用 `babry-gui` 并通过 `BABRY_THEME_ID` 运行时切换 0px 皮肤，不再重复打包 16MB 二进制）**：
  - **首页**：区域截图、全屏截图、打开图片、剪贴板贴图、常驻后台状态与刷新
  - **常规设置**：外观（跟随系统/浅色/深色）、主题切换（主题数 ≥ 2 时自动显示）、**渲染像素上限（`[gui].render_pixels` 自动/手动）**、保存目录、**保存格式（PNG / JXL / JPG）**、**中英文字体浏览与实时预览**、niri 窗口吸附边框、OCR 与翻译自启动
  - **标注工具**：全部 14 种工具（含马赛克块大小与模糊强度）默认粗细/字号、可用范围与实时画布预览
  - **OCR 文字识别**：内置引擎安装/卸载、uv / venv / pip3 / pip 环境探测、PyPI / PyTorch / HuggingFace 镜像源、自定义 CLI / Socket / 启停命令、后台进程启停与状态管理、识别超时、复制后行为
  - **翻译识别（`babry-translate/v1`）**：与 OCR 并列并受 OCR 开启状态门控；内置 NLLB-200 / Ollama / Bing / Google 预设与自定义命令/Socket、PyPI / HuggingFace 镜像源、`uv / venv / pip3` 环境探测与超时设置；截图后弹出 **0px 双栏 OCR + 翻译浮层**（带直角连接箭头、源/目标语言下拉菜单与直角方块加载动画）
- **0px 原生 HUD**：白底蓝框 0px 方形选区角点控制柄、贴靠式参数子栏、效果下拉菜单支持马赛克/高斯模糊 5 种形态（画笔 / 矩形 / 方形 / 圆形 / 椭圆）与独立强度调节、深色 0px 尺寸计数标签、轻薄 2px 直角阴影（`needs_backdrop = false`，无背景模糊开销）。

## 构建与启用

```sh
./themes/snipaste/build.sh
# 或安装到用户主题目录：
./themes/snipaste/build.sh "${XDG_DATA_HOME:-$HOME/.local/share}/babry/themes/snipaste"

./target/release/babry --list-themes
./target/release/babry --settings
```
