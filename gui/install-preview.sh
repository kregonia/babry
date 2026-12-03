#!/bin/sh
# 用户主动安装时才创建桌面入口；正式版、配置和快捷键均不覆盖。
set -eu
cd "$(dirname "$0")/.."
bin=${CARGO_TARGET_DIR:-$PWD/target}/release
data=${XDG_DATA_HOME:-$HOME/.local/share}
base=$data/babry-gpui-preview
units=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
# 验收入口必须能设置内核预算；不把失败悄悄降级为无限额启动。
command -v systemd-run >/dev/null
mkdir -p "$base" "$HOME/.local/bin" "$units"
install -m644 gui/systemd/*.slice "$units/"
systemctl --user daemon-reload
install -m755 "$bin/babry" "$bin/babry-gui" "$base/"
ln -sfn "$base/babry" "$HOME/.local/bin/babry-preview"
install -Dm644 docs/images/babry-mark.svg "$data/icons/hicolor/scalable/apps/io.github.kregonia.BabryPreview.svg"
# 启动器可能没有 ~/.local/bin 在 PATH；Exec 采用桌面规范的双层转义，不走 shell。
python3 - "$HOME/.local/bin/babry-preview" "$data/applications/io.github.kregonia.BabryPreview.desktop" <<'PY'
from pathlib import Path
import sys
exe, dest = sys.argv[1:]
if '\n' in exe or '\r' in exe:
    raise SystemExit('桌面入口不支持带换行的安装路径')
exe = ''.join('\\' + c if c in '\\"`$' else c for c in exe).replace('\\', '\\\\').replace('%', '%%')
path = Path(dest)
path.parent.mkdir(parents=True, exist_ok=True)
path.write_text(Path('gui/babry-preview.desktop').read_text().replace('Exec=babry-preview ', f'Exec="{exe}" '))
PY
printf '已安装有内存限额的预览版：%s/.local/bin/babry-preview --gui\n' "$HOME"
