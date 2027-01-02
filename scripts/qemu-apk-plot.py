#!/usr/bin/env python3
"""Read pixels and native event traces after opening the signed Plot Activity.

The guest creates a mutable Android bitmap and binds it to an ImageView
once. Two real taps mutate that same target and return to the initial graph.
"""

import json
import runpy
import sys
from functools import partial
from pathlib import Path
from tempfile import TemporaryDirectory

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/plot/Plot.apk"
DIGEST = "f55576e231796ef8187ea9397bf538baf84624a35a1ba11e69d893743b5bfee5"
SOURCE = "/home/user/Загрузки/Plot.apk"
SAVED = "/home/user/Android/dev.orbita.plot.apk"
NAVY = (18, 39, 60)
MINT = (104, 232, 199)
GOLD = (249, 203, 99)
STEPS = (
    ("initial", 944, "soft", "240 lx", ((2, 2), (177, 253))),
    ("changed", (336, 682), "bright", "420 lx", ((151, 224),)),
    ("restored", (336, 682), "soft", "240 lx", ((151, 221),)),
)


def near(frame, x, y, rgb, tolerance=11):
    offset = 3 * (480 * y + x)
    return all(abs(frame[offset + i] - v) <= tolerance for i, v in enumerate(rgb))


def extent(frame):
    """Locate only the uniform plot background, independent of shell colors."""
    rows = []
    left, right = 480, 0
    for y in range(336, 704, 2):
        hits = [x for x in range(58, 423, 3) if near(frame, x, y, NAVY)]
        if len(hits) >= 36:
            rows.append(y)
            left, right = min(left, hits[0]), max(right, hits[-1])
    if not rows:
        return None
    width, height = right + 3 - left, rows[-1] + 2 - rows[0]
    if not (280 <= width <= 310 and 159 <= height <= 180 and abs(left + right - 479) < 9):
        return None
    # Refine the two-pixel / three-pixel sampling grid at the boundary.
    def edge(y):
        return [x for x in range(left - 3, right + 4) if near(frame, x, y, NAVY)]
    top, bottom = rows[0], rows[-1]
    if len(edge(top - 1)) >= 108:
        top -= 1
    if len(edge(bottom + 1)) >= 108:
        bottom += 1
    limits = edge(top) + edge(bottom)
    return min(limits), top, max(limits) - min(limits) + 1, bottom - top + 1


def visible(frame, screen, status, previous):
    limits = extent(frame)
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
    # Repainting a previous sample must restore its exact pixels. Exclude
    # unrelated shell motion (clock, press feedback and status indicators).
    region_key = ("bitmap", screen)
    pixels = b"".join(
        frame[3 * (480 * y + x0):3 * (480 * y + x0 + width)]
        for y in range(y0, y0 + height)
    )
    if previous.get(region_key, pixels) != pixels:
        return None
    return {status: text, screen: graph, region_key: pixels}


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=DIGEST, steps=STEPS, visible=visible, marker="PLOT_NATIVE_PASS")


def compare(arm, x86):
    """Compare only application-owned pixels. Clocks and tap feedback can differ."""
    read_ppm = runpy.run_path(str(HERE / "gui-smoke.py"))["read_ppm"]
    samples = {}
    for folder, arch in [(arm, "arm64"), (x86, "x86_64")]:
        report = json.loads((folder / "result.json").read_text())
        trace.require(report["target"] == arch and report["apk_sha256"] == DIGEST,
                      f"wrong target or signed APK in {folder}")
        trace.require(len(report["steps"]) == len(STEPS), f"incomplete report in {folder}")
        for (name, _, screen, status, events), step in zip(STEPS, report["steps"]):
            trace.require(step["frame"] == name and tuple(map(tuple, step["events"])) == events,
                          f"unexpected execution trace at {folder}/{name}")
            w, h, frame = read_ppm(folder / (name + ".ppm"))
            trace.require((w, h) == (480, 1040), "wrong display dimensions")
            found = visible(frame, screen, status, samples)
            trace.require(found is not None,
                          f"graph differs or sample is absent at {folder}/{name}")
            samples.update(found)
    soft, bright = (samples["bitmap", key] for key in ("soft", "bright"))
    trace.require(len(soft) == len(bright) and soft != bright, "missing graph update")
    changed = sum(soft[i:i+3] != bright[i:i+3] for i in range(0, len(soft), 3))
    print(f"PLOT_PIXEL_MATCH pixels={len(soft)//3} changed={changed} residual=0")


def main():
    if len(sys.argv) == 4 and sys.argv[1] == "--compare":
        compare(Path(sys.argv[2]), Path(sys.argv[3]))
        return
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with TemporaryDirectory(prefix="orbita-plot-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_plot",
                               seed="seed-android-plot", runner=partial(exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
