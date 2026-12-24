#!/usr/bin/env bash
# Generate bounded truecolor PNGs from the editable SVG set. Only needed after an SVG edit.
set -euo pipefail
cd "$(dirname "$0")/../assets/icons/tide"
mkdir -p ui
for svg in *.svg; do
    inkscape --export-type=png --export-area-page --export-width=256 --export-filename=- "$svg" |
        convert png:- -resize 128x128 -alpha off -strip -depth 8 "PNG24:ui/${svg%.svg}.png"
done
