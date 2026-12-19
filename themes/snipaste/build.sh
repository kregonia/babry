#!/bin/sh
set -eu
cd "$(dirname "$0")"
root=$(CDPATH='' cd -- "../.." && pwd)
dest="${1:-$root/target/release/themes/snipaste}"

# 1) 构建 0px Snipaste 原生 HUD 动态库（不依赖 GPUI）
cargo build --offline --release --manifest-path Cargo.toml

# 2) 控制台直接复用 babry-gui（运行时按 BABRY_THEME_ID 动态切换 0px Snipaste 皮肤），避免重复打包 16MB 二进制。
mkdir -p "$dest"
cat > "$dest/theme.toml" <<'EOF'
name = "Snipaste 经典"
description = "无圆角、经典蓝灰配色的 Snipaste 风格官方备选主题（完整功能）"
hud = "libbabry_hud.so"
console = "console"
EOF
install -m755 "target/release/libbabry_hud.so" "$dest/libbabry_hud.so"
if [ -x "$dest/../../babry-gui" ]; then
    ln -sfn ../../babry-gui "$dest/console"
elif [ -x "$dest/../../bin/babry-gui" ]; then
    ln -sfn ../../bin/babry-gui "$dest/console"
else
    rm -f "$dest/console"
fi
printf '已构建并安装官方备选主题「Snipaste 经典」（全功能 0px，共享 babry-gui）到：%s\n' "$dest"
