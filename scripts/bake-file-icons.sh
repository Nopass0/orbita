#!/usr/bin/env bash
# Assemble editable vector documents at full resolution. The guest reads only
# the square, straight-alpha PNGs. Keep folder.svg as an independent source.
set -euo pipefail
cd "$(dirname "$0")/../assets/icons/tide/files"
mkdir -p ui
for svg in *.svg; do
    inkscape --export-type=png --export-area-page --export-width=384 --export-filename=- "$svg" |
      convert png:- -filter Lanczos -resize 128x128 -strip -depth 8 "PNG32:ui/${svg%.svg}.png"
done
