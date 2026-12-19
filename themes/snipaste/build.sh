#!/bin/sh
set -eu
cd "$(dirname "$0")"
root=$(CDPATH='' cd -- "../.." && pwd)
dest="${1:-$root/target/release/themes/snipaste}"

# 1) 构建 0px Snipaste 原生 HUD 动态库（不依赖 GPUI）
cargo build --offline --release --manifest-path Cargo.toml

# 2) 使用完整 ui/console/ 代码库 + snipaste 0px 皮肤特性构建全功能控制台
#    （含 OCR 引擎安装/镜像/启停、中英文字体浏览、save_format PNG/JXL/JPG、13 项标注工具等）
CARGO_TARGET_DIR="$PWD/target/console-build" \
    cargo build --offline --locked --release --manifest-path "$root/ui/console/Cargo.toml" --features snipaste

mkdir -p "$dest"
cat > "$dest/theme.toml" <<'EOF'
name = "Snipaste 经典"
description = "无圆角、经典蓝灰配色的 Snipaste 风格官方备选主题（完整功能）"
hud = "libbabry_hud.so"
console = "console"
EOF
install -m755 "target/release/libbabry_hud.so" "$dest/libbabry_hud.so"
install -m755 "target/console-build/release/babry-gui" "$dest/console"
printf '已构建并安装官方备选主题「Snipaste 经典」（全功能 0px）到：%s\n' "$dest"
