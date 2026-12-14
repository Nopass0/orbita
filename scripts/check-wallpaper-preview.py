#!/usr/bin/env python3
"""Verify the selected-wallpaper thumbnail in real 1920×1080 QEMU captures."""

import argparse
from pathlib import Path

from PIL import Image


def thumbnail_score(frame, reference):
    """Compare interior samples against independent decoding and resampling."""
    if frame.size != (1920, 1080) or reference.size != (72, 45):
        raise ValueError("expected reference guest and photo dimensions")
    samples = [(px, py) for px in range(7, 65, 4) for py in range(7, 38, 4)]
    best = 0.0
    for x in range(1007, 1018):
        for y in range(560, 570):
            matches = 0
            for px, py in samples:
                rendered = frame.getpixel((x + px, y + py))
                original = reference.getpixel((px, py))
                matches += sum(abs(c - d) for c, d in zip(rendered, original)) <= 18
            best = max(best, matches / len(samples))
    return best


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture_dir", type=Path, help="output of qemu-wallpaper-first-click.py")
    parser.add_argument("--preset", choices=("alpine", "cloud-castle", "glacier-arc", "umbra-station"), default="alpine")
    args = parser.parse_args()
    asset = Path(__file__).resolve().parent.parent / f"assets/wallpapers/previews/{args.preset}.png"
    source = Image.open(asset).convert("RGB")
    assert source.size == (96, 60)
    # Pillow resize widens its bilinear filter when downsampling. The guest
    # uses four neighbouring pixels at each destination centre instead.
    ref = source.transform((72, 45), Image.Transform.AFFINE,
                           (4 / 3, 0, 0, 0, 4 / 3, 0), Image.Resampling.BILINEAR)
    before = thumbnail_score(Image.open(args.capture_dir / "opened.ppm").convert("RGB"), ref)
    after = thumbnail_score(Image.open(args.capture_dir / f"applied-first-{args.preset}.ppm").convert("RGB"), ref)
    if before > 0.1 or after < 0.95:
        raise AssertionError(f"expected absent→visible thumbnail, saw {before:.1%}→{after:.1%}")
    print(f"selected wallpaper thumbnail: {before:.1%} before, {after:.1%} after")


if __name__ == "__main__":
    main()
