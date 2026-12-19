#!/bin/sh
# 两个独立锁文件，主程序、默认 HUD 插件与工作台放在同目录并装配 themes/default；不动系统安装的稳定版。
set -eu
cd "$(dirname "$0")/../.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --offline --locked --release -p babry --bin babry
cargo build --offline --locked --release -p babry-hud-default-plugin
cargo build --offline --locked --release --manifest-path ui/console/Cargo.toml

release_dir="$CARGO_TARGET_DIR/release"
default_theme="$release_dir/themes/default"
mkdir -p "$default_theme"
cat > "$default_theme/theme.toml" <<'EOF'
name = "默认主题"
description = "Babry 原生磨砂玻璃风格界面"
hud = "libbabry_hud.so"
console = "console"
EOF
install -m755 "$release_dir/libbabry_hud.so" "$default_theme/libbabry_hud.so"
ln -sfn ../../babry-gui "$default_theme/console"

printf '启动工作台：%s/babry --gui\n' "$release_dir"
