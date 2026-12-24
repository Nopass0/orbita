#!/usr/bin/env bash
# The editable SVG uses its first colour by default. data-night changes
# only the immediately preceding attribute so paths stay aligned in both sets.
set -euo pipefail
cd "$(dirname "$0")/../assets/icons/tide"
options=(-alpha off)
format=PNG24
if [[ ${1:-} = files ]]; then
    cd files
    options=()
    format=PNG32
fi
mkdir -p ui/night
bake() {
    inkscape --pipe --export-type=png --export-area-page --export-width=384 --export-filename=- |
        convert png:- -filter Lanczos -resize 128x128 "${options[@]}" -strip -depth 8 "$format:$1"
}
for svg in *.svg; do
    bake "ui/${svg%.svg}.png" < "$svg"
    sed -E 's/(fill|stroke|stop-color)="(#[0-9A-Fa-f]{6})" data-night="(#[0-9A-Fa-f]{6})"/\1="\3"/g' "$svg" |
        bake "ui/night/${svg%.svg}.png"
done
