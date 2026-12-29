#!/usr/bin/env python3
"""Check independent Android string-array copies in a disconnected Orbita Phone."""
from functools import cache, partial
from pathlib import Path
import tempfile

from PIL import Image

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/palette/Palette.apk"
SHA256 = "951cf31c2b614c3525a7297deae6fbe6cd9e6579bf96aec9a2e8165eefdcea2f"
SOURCE = "/home/user/Загрузки/Palette.apk"
SAVED = "/home/user/Android/dev.orbita.palette.apk"

# One event per D8 method, measured separately on both native targets.
STEPS = (
    ("opened", 944, "main", "Dark", ((2, 2), (14, 18))),
    ("edited", 513, "main", "Custom/Dark", ((26, 28),)),
    ("last", 575, "main", "Light", ((9, 11),)),
    ("edited-again", 513, "main", "Custom/Dark", ((26, 28),)),
    ("last-again", 575, "main", "Light", ((9, 11),)),
)
ROWS = {"main": (459, ("Edit copy", "Last tone"))}
WIDTHS = {"Dark": (30, 37), "Light": (33, 41), "Custom/Dark": (94, 105),
          "Edit copy": (76, 89), "Last tone": (76, 89)}


def normalize(points):
    right = max(x for x, _ in points)
    top = min(y for _, y in points)
    return {(right - x, y - top) for x, y in points}


@cache
def reference(word):
    # These two existing screenshots of Viewport show the same words in
    # Orbita's stock TextView. Remove background polarity and alignment.
    path = HERE.parent / "docs/media" / f"orbita-dec26-69-viewport-{word.lower()}.webp"
    with Image.open(path) as image:
        if image.size != (480, 1040):
            raise ValueError("unexpected reference dimensions")
        rgb = image.convert("RGB").tobytes()
    points = {(x, y) for y in range(518, 542) for x in range(110, 162)
              if abs(rgb[(480 * y + x) * 3 + 1] - rgb[(480 * y + 110) * 3 + 1]) > 62}
    if len(points) < 120:
        raise ValueError("missing reference label")
    return normalize(points)


def ends_with(points, word):
    expected = reference(word)
    # Check the original suffix even when the first array has been edited.
    start = max(x for x, _ in points) - max(x for x, _ in expected)
    actual = normalize({(x, y) for x, y in points if x >= start})
    overlap = max(len(expected.intersection((x + dx, y + dy) for x, y in actual))
                  for dx in (-1, 0, 1) for dy in (-1, 0, 1))
    return 3 * overlap >= len(expected) + len(actual)


def visible(frame, screen, status, previous):
    found = trace.visible(frame, screen, status, previous, rows=ROWS, widths=WIDTHS)
    if found is None or not ends_with(found[status], status.split("/")[-1]):
        return None
    # The buttons have the same width. Only the first contains descenders.
    if max(y for _, y in found["Edit copy"]) <= max(y for _, y in found["Last tone"]):
        return None
    return found


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, visible=visible, marker="STRING_ARRAY_CHECK")


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-palette-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_palette", seed="seed-android-palette",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
