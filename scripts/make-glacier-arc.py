#!/usr/bin/env python3
"""Generate the original Glacier Arc wallpaper and its independent thumbnail.

Uses ordered dithering and an RGB PNG output. Reproduction uses NumPy and
Pillow; users of the built-in wallpaper do not need either package.
"""
from argparse import ArgumentParser
from pathlib import Path

import numpy as np
from PIL import Image, ImageOps


def render(width: int = 960, height: int = 540) -> Image.Image:
    x, y = np.meshgrid(np.linspace(0, 1, width), np.linspace(0, 1, height))
    rgb = np.broadcast_to(np.array([5.0, 11.0, 25.0]), x.shape + (3,)).copy()

    def light(a, color):
        rgb[:] += a[..., None] * np.array(color)

    spotlight = np.exp(-((x - .76) / .37) ** 2 - ((y - .45) / .58) ** 2)
    light(spotlight, [8, 29, 55])
    light(np.exp(-((x - .94) / .49) ** 2 - ((y - .11) / .34) ** 2), [10, 8, 34])
    light(np.exp(-((x - .41) / .75) ** 2 - ((y - .93) / .22) ** 2), [2, 9, 18])

    # Translucent, nested arcs curl around the same off-centre light source.
    angle = -.27
    dx, dy = (x - .79) * 1.72, y - .31
    u, v = np.cos(angle) * dx - np.sin(angle) * dy, np.sin(angle) * dx + np.cos(angle) * dy
    ray = np.clip(.22 + 1.12 * x - .25 * y, 0, 1)
    for i, (rx, ry, width_, hue) in enumerate((
        (.98, .55, .12, [15, 77, 123]),
        (.86, .46, .10, [18, 41, 102]),
        (.73, .39, .10, [14, 104, 126]),
        (.63, .34, .09, [23, 82, 111]),
        (.53, .285, .075, [40, 65, 120]),
        (.445, .238, .061, [48, 92, 105]),
    )):
        a = np.arctan2(v / ry, u / rx)
        r = np.sqrt((u / rx) ** 2 + (v / ry) ** 2) - 1
        r += (.035 + i * .002) * np.sin(3 * a + i * .33)
        open_side = 1.0 / (1.0 + np.exp(np.clip((.16 - v + .09 * u) * 16, -30, 30)))
        flare = .31 + .69 * np.exp(-((u - .12) / (.53 - i * .026)) ** 2)
        strength = ray * open_side * flare
        broad = np.exp(-((r + .035) / width_) ** 2)
        glint = np.exp(-((r + .055) / (.012 + i * .0007)) ** 2)
        shade = np.exp(-((r - .103) / .061) ** 2)
        rgb[:] *= 1 - (.23 * strength * shade)[..., None]
        light(strength * broad * .67, hue)
        light(strength * glint * (.38 + .075 * i), [37, 114, 137])
        if i in (2, 4, 5):
            gleam = np.exp(-((u - .065) / .25) ** 2) * np.exp(-((r + .064) / .010) ** 2)
            light(strength * gleam * .58, [95, 137, 125])

    # Keep icon areas calm and the focus away from the centre of the taskbar.
    hold = (.77 + .23 * x) * (1 - .22 * (np.clip(y - .67, 0, .33) / .33) ** 1.5)
    rgb[:] *= hold[..., None]
    bayer = np.array([[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]])
    row, col = np.ogrid[:height, :width]
    rgb[:] += ((bayer[row % 4, col % 4] - 7.5) / 24)[..., None]
    return Image.fromarray(np.clip(np.rint(rgb), 0, 255).astype(np.uint8))


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="wallpaper asset directory")
    args = parser.parse_args()
    image = render()
    (args.output / "previews").mkdir(parents=True, exist_ok=True)
    image.save(args.output / "glacier-arc.png", optimize=True)
    preview = ImageOps.fit(image, (96, 60), method=Image.Resampling.LANCZOS)
    preview.save(args.output / "previews" / "glacier-arc.png", optimize=True)


if __name__ == "__main__":
    main()
