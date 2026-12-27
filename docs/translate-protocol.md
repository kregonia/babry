# Babry 翻译插件协议（`babry-translate/v1`）

Babry 的 OCR 翻译能力通过开放的 `babry-translate/v1` 协议接入，与 `babry-ocr/v1` 保持一致：**支持任意语言编写的本地模型常驻服务、一次性脚本、Ollama/OpenAI 兼容端点或联网翻译适配器**。

## 传输方式（二选一）

在 `~/.config/babry/config.toml` 的 `[translate]` 表中配置 `socket` 或 `command`：

### 1. 本地 Unix Domain Socket（推荐用于本地常驻模型）

```toml
[translate]
socket = "/run/user/1000/babry-translate.sock"
auto_translate = true
source_lang = "auto"
target_lang = "zh-CN"
timeout_ms = 10000
```

Babry 连接后会发送单行 UTF-8 JSON 并关闭写半部（`Shutdown::Write`）：

```json
{
  "protocol": "babry-translate/v1",
  "version": 1,
  "action": "translate",
  "text": "The quick brown fox jumps over the lazy dog.",
  "source_lang": "auto",
  "target_lang": "zh-CN"
}
```

### 2. 外部命令（`command`）

```toml
[translate]
command = ["~/.config/babry/translate/nllb-200/run.py"]
input = "json"   # "json"（默认，stdin 传上述 JSON）或 "text"（stdin 传纯原文）
format = "auto"  # "auto"（默认）/ "json" / "text"
```

外部命令同时会收到以下环境变量与占位符：
- 环境变量：`BABRY_TRANSLATE_SOURCE`、`BABRY_TRANSLATE_TARGET`、`BABRY_TRANSLATE_BACKGROUND`（`1` / `0`）
- 参数占位符（仅数组形式）：`{source}`、`{target}`

## 响应格式

### 标准 JSON

```json
{
  "protocol": "babry-translate/v1",
  "version": 1,
  "text": "敏捷的棕色狐狸跳过了懒惰的狗。",
  "detected_source_lang": "en",
  "target_lang": "zh-CN",
  "error": null
}
```

发生错误时返回非空 `error` 字符串，或以非零退出码退出。

### 纯文本降级

当 `format = "auto"` 或 `"text"` 且输出不是 JSON 对象时，Babry 直接将 stdout 视为译文。

## 安全与超时限制

- 最大响应体积：`4 MiB`；stderr 最大读取：`64 KiB`
- `timeout_ms` 范围：`100..=300000`（默认 `10000` ms）
- 外部命令运行在独立进程组，超时后发送 `SIGKILL` 清理整个进程组

## OCR 前置门控与内置适配器

- **OCR 前置门控**：翻译功能仅在 `[ocr]` 已配置且未关闭时启用；OCR 关闭或未配置时，运行时不会启动翻译后台，浮层也不会显示翻译按钮或译文栏。
- **内置托管适配器**：工作台将内置预设安装到 `~/.config/babry/translate/<id>/`（含 `nllb-200`、`ollama`、`bing`、`google`），使用 `.babry-translate` 标记管理归属，并在启动工作台时自动同步托管的 `run.py`。
- **界面与镜像配置**：详见 [工作台说明（翻译识别）](../ui/console/README.md#翻译识别babry-translatev1)。
