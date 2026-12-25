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
elif [[ $kind != glass ]]; then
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
if [[ $kind = glass ]]; then mkdir -p ui/glass; fi
bake() {
    inkscape --pipe --export-type=png --export-area-page --export-width=384 --export-filename=- |
        convert png:- -filter Lanczos -resize 128x128 -strip -depth 8 "PNG32:$1"
}
for svg in *.svg; do
    # An optional second argument limits the build to one source stem.
    if [[ -n ${2:-} && $svg != "$2.svg" ]]; then continue; fi
    if [[ $kind = glass ]]; then
        # Use the same viewBox and contact shadow for every independent
        # symbol. Keep the board in the source SVG for editing as a set.
        name=${svg%.svg}
        grep -Fq "id=\"$name\"" glass/symbols.svg
        {
            sed -e '/<g id="overview">/,$d' \
                -e '1s/640/128/g;1s/512/128/g' glass/symbols.svg
            printf '  <use xlink:href="#%s" filter="url(#contact)"/>\n</svg>\n' "$name"
        } | bake "ui/glass/$name.png"
        continue
    fi
    foreground "$svg" | bake "ui/${svg%.svg}.png"
    foreground "$svg" | sed -E 's/(fill|stroke|stop-color)="(#[0-9A-Fa-f]{6})" data-night="(#[0-9A-Fa-f]{6})"/\1="\3"/g' |
        bake "ui/night/${svg%.svg}.png"
done
