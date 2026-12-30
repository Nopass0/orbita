#!/usr/bin/env python3
"""Check Holo insets, a resumed title and private check state on Orbita Phone."""
from functools import partial
import hashlib
from pathlib import Path
import runpy
import tempfile
import time

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/margin/Margin.apk"
SHA256 = "99a0e8ed64a8af64ac8c81198491d318f5733d2f923ab91cadfd9385a7fe4365"
PACKAGE = "dev.orbita.margin"
SOURCE = "/home/user/Загрузки/Margin.apk"
SAVED = f"/home/user/Android/{PACKAGE}.apk"
STATE = f"/home/user/Android/.storage/{PACKAGE}.prs"
TITLE = "Reading preferences"
glyphs = runpy.run_path(str(HERE / "qemu-apk-panels.py"))["glyphs"]

# One construction and one creation event per open. The latter includes
# the whole committed lifecycle. A native checkbox runs no APK callback.
START = ((2, 2), (41, 50))
STEPS = (
    ("opened", 944, "off", TITLE, START),
    ("wrapped", (270, 526), "on", TITLE, ()),
    ("reopened", 944, "on", TITLE, START),
    ("unwrapped", (270, 526), "off", TITLE, ()),
    ("after-change", 944, "off", TITLE, START),
)


def record(checked):
    def field(raw):
        return bytes([len(raw)]) + raw

    package = PACKAGE.encode("ascii")
    return (b"ORBPREF\x01" + field(package) + bytes.fromhex(SHA256)
            + b"\x01" + field(package + b"_preferences") + field(b"wrap")
            + bytes([1, int(checked)]))


def snapshot(read, stage):
    if stage in {"review", "installed", "opened"}:
        trace.require(read(STATE) is None, f"premature private state at {stage}")
        return None
    on, off = record(True), record(False)
    before, expected = {
        "wrapped": (None, on), "reopened": (on, on),
        "unwrapped": (on, off), "after-change": (off, off),
    }[stage]
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        actual = read(STATE)
        if actual == expected:
            return {"bytes": len(actual), "sha256": hashlib.sha256(actual).hexdigest()}
        trace.require(actual == before, f"wrong private state at {stage}")
        time.sleep(0.3)
    raise TimeoutError(f"preference did not settle at {stage}")


def visible(frame, screen, status, previous):
    if len(frame) != 480 * 1040 * 3 or screen not in ("off", "on") or status != TITLE:
        return None

    def green(x, y):
        return frame[3 * (480 * y + x) + 1]

    # The centered 214px page gains 48px at its top, from y=393 to 655.
    # Require both light/dark edges. Clipping to 40px, missing the inset or
    # showing the old title should not satisfy the first-screen check.
    for x in (182, 302, 390):
        if any(green(x, y) < 195 for y in (395, 437, 652)):
            return None
        if any(green(x, y) > 110 for y in (390, 657)):
            return None
    title = {(x, y) for y in range(76, 103) for x in range(63, 310)
             if abs(green(x, y) - green(319, y)) > 70}
    if len(title) < 250 or not 149 <= max(x for x, _ in title) - min(x for x, _ in title) <= 207:
        return None
    masks = {TITLE: title}
    for label, x, y, low, high in (
        ("Reader", 36, 476, 41, 64), ("Wrap lines", 71, 526, 58, 87),
        ("File type", 36, 576, 49, 78), ("Plain text", 36, 620, 53, 85),
    ):
        item = glyphs(frame, x, y)
        if item is None or not low <= item[0] <= high:
            return None
        masks[label] = item[1]
    if any(len(previous[name] ^ mask) * 5 > len(previous[name])
           for name, mask in masks.items() if name in previous):
        return None
    accent = 0
    for y in range(510, 542):
        for x in range(43, 70):
            offset = 3 * (480 * y + x)
            accent += frame[offset + 2] - frame[offset] > 110
    if not (150 <= accent <= 340 if screen == "on" else accent <= 8):
        return None
    return masks


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, marker="MARGIN_CHECK",
                   visible=visible, snapshot=partial(snapshot, read))


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-margin-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_margin", seed="seed-android-margin",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
