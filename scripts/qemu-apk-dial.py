#!/usr/bin/env python3
"""Verify the signed progress-ring Activity in Orbita Phone, including two physical taps."""
import apk_canvas_trace as canvas
from apk_canvas_trace import near

DIGEST = "2f76663a088a35de36197c237fcfe96bcf6396227bbd6f168d569199a29b72c9"
STEPS = (
    ("initial", 944, "quarter", "25%", ((2, 2), (117, 173))),
    ("changed", (336, 682), "advanced", "75%", ((89, 138),)),
    ("restored", (336, 682), "quarter", "25%", ((89, 134),)),
)
BACKGROUND = (16, 35, 58)
ACTIVE = (90, 237, 198)
TRACK = (46, 73, 97)


def visible(frame, screen, status, previous):
    limits = canvas.extent(frame, BACKGROUND)
    if limits is None:
        return None
    x0, y0, width, height = limits

    def match(x, y, color):
        return near(frame, x0 + x * width // 320, y0 + y * height // 184, color, 16)

    expected = ACTIVE if screen == "advanced" else TRACK
    # Two independent shapes must advance together: an arc around (86, 92)
    # and a bar ranging from 176 to 296, both in source-pixel coordinates.
    if not (match(127, 133, ACTIVE) and match(28, 92, expected) and
            match(189, 101, ACTIVE) and match(227, 101, expected) and match(285, 101, TRACK)):
        return None
    label = {(x, y) for x in range(45, 127) for y in range(72, 106)
             if match(x, y, (239, 249, 255))}
    if len(label) < 75:
        return None
    pixels = canvas.capture(frame, limits, screen, previous)
    if pixels is None:
        return None
    return {status: label, ("bitmap", screen): pixels}


if __name__ == "__main__":
    canvas.main(__doc__, "Dial", DIGEST, STEPS, visible)
