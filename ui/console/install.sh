#!/bin/sh
# 同时支持源码树和解压后的二进制发行包。只安装用户文件，不写配置或快捷键。
set -eu
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
if [ -x "$here/bin/babry" ]; then
    bin=$here/bin; icon=$here/babry-mark.svg
else
    bin=${CARGO_TARGET_DIR:-$here/../target}/release; icon=$here/../docs/images/babry-mark.svg
fi
data=${XDG_DATA_HOME:-$HOME/.local/share}
base=$data/babry/bin
themes_dest=$data/babry/themes
units=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
for name in babry babry-gui; do test -x "$bin/$name" || { echo "缺少 $bin/$name" >&2; exit 1; }; done
test -f "$bin/themes/default/libbabry_hud.so" || { echo "缺少 $bin/themes/default/libbabry_hud.so" >&2; exit 1; }
command -v systemd-run >/dev/null
install -Dm644 "$here/systemd/babry.slice" "$units/babry.slice"
install -Dm644 "$here/systemd/babry-background.slice" "$units/babry-background.slice"
systemctl --user daemon-reload
mkdir -p "$base" "$HOME/.local/bin" "$themes_dest/default"
install -m755 "$bin/babry" "$bin/babry-gui" "$here/babry-launch" "$base/"
install -m644 "$bin/themes/default/theme.toml" "$themes_dest/default/theme.toml"
install -m755 "$bin/themes/default/libbabry_hud.so" "$themes_dest/default/libbabry_hud.so"
ln -sfn ../../bin/babry-gui "$themes_dest/default/console"
if [ -f "$bin/themes/snipaste/libbabry_hud.so" ] && [ -x "$bin/themes/snipaste/console" ]; then
    mkdir -p "$themes_dest/snipaste"
    install -m644 "$bin/themes/snipaste/theme.toml" "$themes_dest/snipaste/theme.toml"
    install -m755 "$bin/themes/snipaste/libbabry_hud.so" "$themes_dest/snipaste/libbabry_hud.so"
    install -m755 "$bin/themes/snipaste/console" "$themes_dest/snipaste/console"
fi
ln -sfn "$base/babry-launch" "$HOME/.local/bin/babry"
install -Dm644 "$icon" "$data/icons/hicolor/scalable/apps/io.github.kregonia.Babry.svg"
# 桌面环境的 PATH 可能不同于 shell；按 Desktop Entry 的规则转义绝对路径。
python3 - "$here/io.github.kregonia.Babry.desktop" "$HOME/.local/bin/babry" "$data/applications/io.github.kregonia.Babry.desktop" <<'PY'
from pathlib import Path
import sys
src, exe, dest = sys.argv[1:]
if '\n' in exe or '\r' in exe:
    raise SystemExit('桌面入口不支持带换行的路径')
exe = ''.join('\\' + c if c in '\\"`$' else c for c in exe).replace('\\', '\\\\').replace('%', '%%')
path = Path(dest)
path.parent.mkdir(parents=True, exist_ok=True)
path.write_text(Path(src).read_text().replace('Exec=babry ', f'Exec="{exe}" '))
PY
printf '已安装 Babry 工作台：%s/.local/bin/babry --gui\n' "$HOME"
