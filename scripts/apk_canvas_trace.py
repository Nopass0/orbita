"""Compare native Canvas output from two Orbita guests without reading the host UI."""
import json
import runpy
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent


def near(frame, x, y, rgb, tolerance=11):
    offset = 3 * (480 * y + x)
    return all(abs(frame[offset + i] - v) <= tolerance for i, v in enumerate(rgb))


def extent(frame, background):
    """Find the 320×184 source bitmap scaled into the centered ImageView."""
    rows = []
    left, right = 480, 0
    for y in range(336, 704, 2):
        hits = [x for x in range(58, 423, 3) if near(frame, x, y, background)]
        if len(hits) >= 36:
            rows.append(y)
            left, right = min(left, hits[0]), max(right, hits[-1])
    if not rows:
        return None
    width, height = right + 3 - left, rows[-1] + 2 - rows[0]
    if not (280 <= width <= 310 and 159 <= height <= 180 and abs(left + right - 479) < 9):
        return None

    def edge(y):
        return [x for x in range(left - 3, right + 4) if near(frame, x, y, background)]
    top, bottom = rows[0], rows[-1]
    if len(edge(top - 1)) >= 108:
        top -= 1
    if len(edge(bottom + 1)) >= 108:
        bottom += 1
    limits = edge(top) + edge(bottom)
    return min(limits), top, max(limits) - min(limits) + 1, bottom - top + 1


def capture(frame, limits, key, previous):
    # Ignore the clock, button feedback and the rest of the host shell.
    # The exact same visual state must restore all original content pixels.
    x0, y0, width, height = limits
    pixels = b"".join(
        frame[3 * (480 * y + x0):3 * (480 * y + x0 + width)]
        for y in range(y0, y0 + height)
    )
    if previous.get(("bitmap", key), pixels) != pixels:
        return None
    return pixels


def compare(arm, x86, *, name, digest, steps, visible, compare_pair=(0, 1)):
    read_ppm = runpy.run_path(str(HERE / "gui-smoke.py"))["read_ppm"]
    samples = {}
    for folder, arch in [(arm, "arm64"), (x86, "x86_64")]:
        report = json.loads((folder / "result.json").read_text())
        trace.require(report["target"] == arch and report["apk_sha256"] == digest,
                      f"wrong target or signed APK in {folder}")
        trace.require(len(report["steps"]) == len(steps), f"incomplete report in {folder}")
        for (frame_id, _, screen, status, events), step in zip(steps, report["steps"]):
            trace.require(step["frame"] == frame_id and tuple(map(tuple, step["events"])) == events,
                          f"unexpected execution trace at {folder}/{frame_id}")
            w, h, frame = read_ppm(folder / (frame_id + ".ppm"))
            trace.require((w, h) == (480, 1040), "wrong display dimensions")
            found = visible(frame, screen, status, samples)
            trace.require(found is not None,
                          f"unexpected state or missing canvas at {folder}/{frame_id}")
            samples.update(found)
    first, second = (samples["bitmap", steps[i][2]] for i in compare_pair)
    trace.require(len(first) == len(second) and first != second, "missing visual update")
    changed = sum(first[i:i+3] != second[i:i+3] for i in range(0, len(first), 3))
    print(f"{name.upper()}_PIXEL_MATCH pixels={len(first)//3} changed={changed} residual=0")


def main(doc, name, digest, steps, visible, *, perform=None, compare_pair=(0, 1)):
    if len(sys.argv) == 4 and sys.argv[1] == "--compare":
        compare(Path(sys.argv[2]), Path(sys.argv[3]), name=name, digest=digest,
                steps=steps, visible=visible, compare_pair=compare_pair)
        return
    slug = name.lower()
    apk = HERE.parent / f"crates/orbita-apk/tests/{slug}/{name}.apk"
    source = f"/home/user/Загрузки/{name}.apk"
    saved = f"/home/user/Android/dev.orbita.{slug}.apk"
    args = trace.release["parse"](trace.release["phone_arguments"](doc))

    def run(phone, read, wait, expected):
        trace.exercise(phone, read, wait, expected, arm=args.arm, source=source, saved=saved,
                       digest=digest, steps=steps, visible=visible,
                       marker=f"{name.upper()}_NATIVE_PASS", perform=perform)

    with TemporaryDirectory(prefix=f"orbita-{slug}-") as temp:
        trace.release["check"](args, Path(temp).resolve(), apk, name=f"android_{slug}",
                               seed=f"seed-android-{slug}", runner=run,
                               source=source, saved=saved)
