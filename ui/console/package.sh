#!/bin/sh
# 在仓库根目录以外暂存资产；本地发布与 CI 使用同一包结构和校验清单。
set -eu
cd "$(dirname "$0")/../.."
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml","rb"))["package"]["version"])')
name=babry-amd64-linux-v$version
out=${1:?用法: ui/console/package.sh 输出目录}
mkdir -p "$out"; out=$(cd "$out" && pwd)
bin=${CARGO_TARGET_DIR:-$PWD/target}/release
stage=$(mktemp -d); trap 'rm -rf "$stage"' EXIT
base=$stage/$name
mkdir -p "$base/bin/themes/default" "$base/licenses/gpui"

check_elf_glibc() {
    target=$1
    file "$target" | grep -q 'ELF 64-bit.*x86-64'
    symbols=$(objdump -T "$target")
    highest=$(printf '%s\n' "$symbols" | grep -oE 'GLIBC_[0-9]+\.[0-9]+' | sort -Vu | tail -1 || true)
    if [ -n "$highest" ]; then
        [ "$(printf '%s\n' GLIBC_2.39 "$highest" | sort -V | tail -1)" = GLIBC_2.39 ] || {
            echo "$target 需要 $highest，停止发布" >&2
            exit 1
        }
    fi
}

for tool in babry babry-gui; do
    check_elf_glibc "$bin/$tool"
    install -m755 "$bin/$tool" "$base/bin/"
done

hud_so="$bin/themes/default/libbabry_hud.so"
if [ ! -f "$hud_so" ]; then
    hud_so="$bin/libbabry_hud.so"
fi
check_elf_glibc "$hud_so"
install -m755 "$hud_so" "$base/bin/themes/default/libbabry_hud.so"
if [ -f "$bin/themes/default/theme.toml" ]; then
    install -m644 "$bin/themes/default/theme.toml" "$base/bin/themes/default/theme.toml"
else
    cat > "$base/bin/themes/default/theme.toml" <<'EOF'
name = "默认主题"
description = "Babry 原生磨砂玻璃风格界面"
hud = "libbabry_hud.so"
console = "console"
EOF
fi
ln -sfn ../../babry-gui "$base/bin/themes/default/console"

if [ -f "$bin/themes/snipaste/libbabry_hud.so" ] && [ -x "$bin/themes/snipaste/console" ]; then
    mkdir -p "$base/bin/themes/snipaste"
    check_elf_glibc "$bin/themes/snipaste/libbabry_hud.so"
    check_elf_glibc "$bin/themes/snipaste/console"
    install -m644 "$bin/themes/snipaste/theme.toml" "$base/bin/themes/snipaste/theme.toml"
    install -m755 "$bin/themes/snipaste/libbabry_hud.so" "$base/bin/themes/snipaste/libbabry_hud.so"
    install -m755 "$bin/themes/snipaste/console" "$base/bin/themes/snipaste/console"
fi

test "$("$base/bin/babry" --version)" = "babry $version"
"$base/bin/babry" --list-themes >/dev/null
install -m755 ui/console/install.sh ui/console/babry-launch "$base/"
cp -r ui/console/systemd "$base/"; cp ui/console/io.github.kregonia.Babry.desktop LICENSE docs/images/babry-mark.svg "$base/"
cp ui/console/vendor/gpui/LICENSE-APACHE "$base/licenses/gpui/"
cp "docs/releases/v$version.md" "$base/README.md"
tar -C "$stage" -czf "$out/$name.tar.gz" "$name"
install -m755 "$base/bin/babry" "$out/$name"
(cd "$out" && sha256sum "$name" "$name.tar.gz" > SHA256SUMS)
