#!/usr/bin/env bash
# The editable SVG uses its first colour by default. data-night changes
# only the immediately preceding attribute so paths stay aligned in both sets.
set -euo pipefail
cd "$(dirname "$0")/../assets/icons/tide"
# App backgrounds are composed in the same pass as the refracted scene.
# Keep both PNG sets straight-alpha; document art has no glass field.
kind=${1:-apps}
if [[ $kind = files ]]; then
    cd files
else
    python3 -I ../../../scripts/icon-fields.py
fi
foreground() {
    if [[ $kind = files ]]; then
        cat "$1"
    else
        sed '/fill="url(#field)"/d' "$1"
    fi
}
mkdir -p ui/night
bake() {
    inkscape --pipe --export-type=png --export-area-page --export-width=384 --export-filename=- |
        convert png:- -filter Lanczos -resize 128x128 -strip -depth 8 "PNG32:$1"
}
for svg in *.svg; do
    foreground "$svg" | bake "ui/${svg%.svg}.png"
    foreground "$svg" | sed -E 's/(fill|stroke|stop-color)="(#[0-9A-Fa-f]{6})" data-night="(#[0-9A-Fa-f]{6})"/\1="\3"/g' |
        bake "ui/night/${svg%.svg}.png"
done
