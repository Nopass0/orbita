#!/usr/bin/env python3
"""Regenerate small opaque preview art from the built-in PNGs."""
from argparse import ArgumentParser
from pathlib import Path
import io
from PIL import Image, ImageOps

ROOT = Path(__file__).resolve().parents[1] / "assets" / "wallpapers"
NAMES = ("alpine", "rainforest", "rice-terraces", "pixel-castle", "cloud-castle", "glacier-arc", "umbra-station")
SIZE = (96, 60)


def preview(source):
    """Center-cover to match the settings cards without stretching the art."""
    with Image.open(source) as image:
        if image.mode != "RGB":
            raise ValueError(f"{source.name}: expected opaque RGB")
        # Avoid softening authored pixels on the castle; photos use downsampling.
        sample = Image.Resampling.NEAREST if source.stem == "pixel-castle" else Image.Resampling.LANCZOS
        output = ImageOps.fit(image, SIZE, method=sample)
    data = io.BytesIO()
    output.save(data, format="PNG", optimize=True)
    return data.getvalue()


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="check without writing")
    args = parser.parse_args()
    target = ROOT / "previews"
    if not args.check:
        target.mkdir(exist_ok=True)
    for name in NAMES:
        bytes_ = preview(ROOT / f"{name}.png")
        if len(bytes_) > 20 * 1024:
            raise ValueError(f"{name}: preview exceeds 20 KiB")
        output = target / f"{name}.png"
        if args.check:
            if output.read_bytes() != bytes_:
                raise SystemExit(f"{name}: preview differs; regenerate")
        else:
            output.write_bytes(bytes_)
    print(f"Verified {len(NAMES)} bounded {SIZE[0]} × {SIZE[1]} RGB previews")


if __name__ == "__main__":
    main()
