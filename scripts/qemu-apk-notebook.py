#!/usr/bin/env python3
"""Check two DEX Application initializers on an offline Orbita Phone.

Each Open constructs a new Application. Settings and Done use the same
Application as the parent Activity. Use --arm for the AArch64 image.
"""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/notebook/Notebook.apk"
SHA256 = "42ac5224cf845a98ecffbd3892f47c8d3c25beb457bf529ca2d83911979d3003"
SOURCE = "/home/user/Загрузки/Notebook.apk"
SAVED = "/home/user/Android/dev.orbita.notebook.apk"

# The first native event includes both static initializers, followed by
# the complete constructor chain. Only a new Open may repeat that event.
START = ((9, 12), (2, 2), (10, 17))
DETAIL = ((5, 5), (2, 2), (11, 15))
DONE = ((2, 2),)
HOME = "Private notebook"
STEPS = (
    ("opened", 944, "home", HOME, START),
    ("settings", 544, "detail", "42", DETAIL),
    ("returned", 566, "home", HOME, DONE),
    ("settings-again", 544, "detail", "42", DETAIL),
    ("returned-again", 566, "home", HOME, DONE),
    ("reopened", 944, "home", HOME, START),
    ("reopened-settings", 544, "detail", "42", DETAIL),
)
ROWS = {"home": (490, ("Notebook settings",)), "title": (468, ()), "button": (566, ())}
WIDTHS = {HOME: (118, 151), "Notebook settings": (143, 184), "Page limit": (64, 89), "Done": (36, 51)}


def limit_mask(frame):
    """The two digits contain fewer pixels than a full text label."""
    dots = set()
    for row in range(495, 532):
        offset = 3 * (480 * row + 86) + 1
        paper = frame[offset]
        for x, sample in enumerate(frame[offset:offset + 3 * 308:3], 86):
            if abs(sample - paper) > 62:
                dots.add((x, row))
    if len(dots) < 55:
        return None
    left = min(x for x, _ in dots)
    right = max(x for x, _ in dots)
    if abs(left + right - 479) > 8 or not 16 <= right - left + 1 <= 26:
        return None
    top = min(y for _, y in dots)
    return {(x, y - top) for x, y in dots}


def visible(frame, screen, status, previous):
    check = partial(trace.visible, rows=ROWS, widths=WIDTHS)
    if screen == "home":
        return check(frame, screen, status, previous)
    title = check(frame, "title", "Page limit", previous)
    button = check(frame, "button", "Done", previous)
    mask = limit_mask(frame)
    if not title or not button or not mask or screen != "detail" or status != "42":
        return None
    if status in previous and len(previous[status] ^ mask) > len(previous[status]) // 5:
        return None
    return {**title, **button, status: mask}


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, visible=visible, marker="NOTEBOOK_CHECK")


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-notebook-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_notebook", seed="seed-android-notebook",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
