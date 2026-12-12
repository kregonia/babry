#!/bin/sh
# Regenerate the embedded tray and workbench images after editing the SVG.
set -eu
cd "$(dirname "$0")/../docs/images"
mkdir -p tray
for size in 16 20 24 32 48; do
    rsvg-convert -w "$size" -h "$size" -o "tray/$size.png" babry-mark.svg
done
