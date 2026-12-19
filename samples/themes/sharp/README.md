# 直角极简主题示例 (`samples/themes/sharp`)

这是一个完整的第三方 Babry 主题包示例，同时替换了**截图原生 HUD**（`libbabry_hud.so`）与**独立控制工作台**（`console`）：

- **0px 全直角、无阴影**：`shadow_margin() -> 0.0`
- **纯色高对比、无背景模糊**：`needs_backdrop() -> false`（宿主跳过高斯模糊采样）
- **独立控制台程序**：顶部横向选项卡 + 2px 青绿强调线 + 0px 直角表单，遵守 `BABRY_EXE` / `--settings` / `--list-themes` / `presentation` 协议

## 构建与试用

在完成主仓库编译（`./ui/console/build.sh`）后运行：

```sh
# 1) 构建并安装到 target/release/themes/sharp（用于本地调试）
./samples/themes/sharp/build.sh

# 或直接安装到用户主题目录（~/.local/share/babry/themes/sharp）
./samples/themes/sharp/build.sh "${XDG_DATA_HOME:-$HOME/.local/share}/babry/themes/sharp"

# 2) 验证发现并打开控制台切换主题
./target/release/babry --list-themes
./target/release/babry --settings
```
