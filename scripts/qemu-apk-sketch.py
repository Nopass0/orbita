#!/usr/bin/env python3
"""Validate onDraw, invalidation, a no-redraw event and an empty chart on Orbita Phone."""
import apk_canvas_trace as canvas
from apk_canvas_trace import near

DIGEST = "296ab6a45486318a37fd1860f38cb0070539049f5e3f8e760a689c4b5c7f42a1"
STEPS = (
    ("initial", 944, "start", "54", ((2, 2), (256, 455))),
    ("changed", (340, 594), "next", "47", ((121, 287),)),
    ("held", (340, 716), "next", "47", ((6, 10),)),
    ("empty", (340, 654), "empty", "No samples", ((40, 122),)),
    ("single", (340, 594), "single", "84", ((86, 202),)),
)
BACKGROUND = (19, 38, 59)
INK = (101, 224, 199)
WHITE = (239, 246, 252)


def bounds(frame):
    # TraceView leaves the outside of its background intact. Find the rigid
    # rectangle before checking the moving paths, never the surrounding card.
    rows = []
    for y in range(166, 683, 3):
        hits = [x for x in range(32, 449, 5) if near(frame, x, y, BACKGROUND, 3)]
        if len(hits) > 50 and hits[-1] - hits[0] > 300:
            rows.append((y, hits[0], hits[-1]))
    if not rows:
        return None
    top, left, right = rows[0]
    bottom = rows[-1][0]
    if not 140 <= bottom - top <= 152:
        return None
    while left > 26 and near(frame, left - 1, top, BACKGROUND, 3):
        left -= 1
    while right < 453 and near(frame, right + 1, top, BACKGROUND, 3):
        right += 1
    while top > 130 and near(frame, left + 4, top - 1, BACKGROUND, 3):
        top -= 1
    while bottom < 800 and near(frame, left + 4, bottom + 1, BACKGROUND, 3):
        bottom += 1
    if abs(left + right - 479) > 5 or abs(bottom + 1 - top - 150) > 1:
        return None
    return left, top, right + 1 - left, bottom + 1 - top


def visible(frame, screen, status, previous):
    rect = bounds(frame)
    if rect is None:
        return None
    left, top, width, height = rect

    def hits(x0, y0, x1, y1, color, tolerance):
        return {(x, y) for y in range(y0, y1) for x in range(x0, x1)
                if near(frame, left + x, top + y, color, tolerance)}

    label = hits(10, 3, 128, 27, WHITE, 60)
    if len(label) < 26 or (max(x for x, _ in label) >= 60) != (screen == "empty"):
        return None
    stroke = hits(9, 29, width - 9, height - 8, INK, 35)
    if (len(stroke) >= 180) != (screen in ("start", "next")):
        return None
    if screen != "empty":
        x = 14 if screen == "single" else width - 14
        y = round(height - 16 - (height - 48) * int(status) / 100)
        if len(hits(x - 6, y - 6, x + 7, y + 7, WHITE, 40)) < 8:
            return None
    elif stroke:
        return None
    pixels = canvas.capture(frame, rect, screen, previous)
    if pixels is None:
        return None
    return {status: label, ("bitmap", screen): pixels}


if __name__ == "__main__":
    canvas.main(__doc__, "Sketch", DIGEST, STEPS, visible)
