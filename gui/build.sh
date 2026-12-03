#!/bin/sh
# 两个独立锁文件，二进制放在同目录；不动系统安装的稳定版。
set -eu
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --offline --locked --release --bin babry
cargo build --offline --locked --release --manifest-path gui/Cargo.toml
printf '启动工作台：%s/release/babry --gui\n' "$CARGO_TARGET_DIR"
