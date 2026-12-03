#!/bin/sh
# 在仓库根目录以外暂存资产；本地发布与 CI 使用同一包结构和校验清单。
set -eu
cd "$(dirname "$0")/.."
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml","rb"))["package"]["version"])')
name=babry-amd64-linux-v$version
out=${1:?用法: gui/package.sh 输出目录}
mkdir -p "$out"; out=$(cd "$out" && pwd)
bin=${CARGO_TARGET_DIR:-$PWD/target}/release
stage=$(mktemp -d); trap 'rm -rf "$stage"' EXIT
base=$stage/$name
mkdir -p "$base/bin" "$base/licenses/gpu-alloc"
for tool in babry babry-gui; do
    file "$bin/$tool" | grep -q 'ELF 64-bit.*x86-64'
    symbols=$(objdump -T "$bin/$tool")
    highest=$(printf '%s\n' "$symbols" | grep -oE 'GLIBC_[0-9]+\.[0-9]+' | sort -Vu | tail -1)
    [ -n "$highest" ] && [ "$(printf '%s\n' GLIBC_2.39 "$highest" | sort -V | tail -1)" = GLIBC_2.39 ] || { echo "$tool 需要 $highest，停止发布" >&2; exit 1; }
    install -m755 "$bin/$tool" "$base/bin/"
done
test "$("$base/bin/babry" --version)" = "babry $version"
install -m755 gui/install.sh gui/babry-launch "$base/"
cp -r gui/systemd "$base/"; cp gui/io.github.kregonia.Babry.desktop LICENSE docs/images/babry-mark.svg "$base/"
cp gui/vendor/gpu-alloc/license/* "$base/licenses/gpu-alloc/"
cp "docs/releases/v$version.md" "$base/README.md"
tar -C "$stage" -czf "$out/$name.tar.gz" "$name"
install -m755 "$base/bin/babry" "$out/$name"
(cd "$out" && sha256sum "$name" "$name.tar.gz" > SHA256SUMS)
