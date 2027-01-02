#!/usr/bin/env python3
"""Read pixels and native event traces after opening the signed Plot Activity.

The guest creates a mutable Android bitmap and binds it to an ImageView
once. Two real taps mutate that same target and return to the initial graph.
"""

import apk_canvas_trace as canvas
from apk_canvas_trace import near

DIGEST = "f55576e231796ef8187ea9397bf538baf84624a35a1ba11e69d893743b5bfee5"
NAVY = (18, 39, 60)
MINT = (104, 232, 199)
GOLD = (249, 203, 99)
STEPS = (
    ("initial", 944, "soft", "240 lx", ((2, 2), (177, 253))),
    ("changed", (336, 682), "bright", "420 lx", ((151, 224),)),
    ("restored", (336, 682), "soft", "240 lx", ((151, 221),)),
)


def visible(frame, screen, status, previous):
    limits = canvas.extent(frame, NAVY)
    if limits is None:
        return None
    x0, y0, width, height = limits
    bright = screen == "bright"
    accent, other = (GOLD, MINT) if bright else (MINT, GOLD)

    def region(left, top, right, bottom):
        return ((x, y) for y in range(y0 + top * height // 184, y0 + bottom * height // 184)
                for x in range(x0 + left * width // 320, x0 + right * width // 320))

    # The APK checks its own unscaled getPixel here. Independently verify
    # both the scaled bitmap and the moving endpoint of the line on screen.
    flag = list(region(272, 15, 300, 32))
    if sum(near(frame, x, y, accent, 20) for x, y in flag) < 33:
        return None
    if any(near(frame, x, y, other, 20) for x, y in flag):
        return None
    cy = 44 if bright else 81
    dot = list(region(290, cy - 9, 310, cy + 10))
    if sum(near(frame, x, y, (255, 255, 255), 30) for x, y in dot) < 6:
        return None
    text = {(x, y) for x, y in region(14, 9, 107, 37)
            if near(frame, x, y, (239, 249, 255), 65)}
    graph = {(x, y) for x, y in region(14, 35, 310, 139) if near(frame, x, y, accent, 30)}
    if len(text) < 110 or len(graph) < 300:
        return None
    pixels = canvas.capture(frame, limits, screen, previous)
    if pixels is None:
        return None
    return {status: text, screen: graph, ("bitmap", screen): pixels}


if __name__ == "__main__":
    canvas.main(__doc__, "Plot", DIGEST, STEPS, visible)
