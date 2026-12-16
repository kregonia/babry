#!/bin/sh
set -eu
cd "$(dirname "$0")"
cargo build --offline --release

dest="${1:-../../../target/release/themes/sharp}"
mkdir -p "$dest"
cat > "$dest/theme.toml" <<'EOF'
name = "直角极简"
description = "无圆角、无阴影、高对比度纯色直角控制台 + HUD（Sample 主题）"
hud = "libbabry_hud.so"
console = "console"
EOF
install -m755 "target/release/libbabry_hud.so" "$dest/libbabry_hud.so"
install -m755 "target/release/console" "$dest/console"
printf '已构建并安装 sample 主题（HUD + 控制台）到：%s\n' "$dest"
