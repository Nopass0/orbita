#!/usr/bin/env python3
"""Check both class loader results on an offline Orbita phone.

Install the signed ClassPath APK and verify each protected event and screen.
Use --arm for AArch64. The default guest runs x86-64 Orbita Phone.
"""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/classpath/ClassPath.apk"
SHA256 = "cf3078f3b8eed4ce0fea2e2b4f7a4ad3e2ad1f7c7c47be0cc5dc9eb33f2b53a2"
SOURCE = "/home/user/Загрузки/ClassPath.apk"
SAVED = "/home/user/Android/dev.orbita.classpath.apk"
FIRST = "Choose a class"
ACTIVITY = "dev.orbita.classpath.LookupActivity"
HELPER = "dev.orbita.classpath.Helper"

# Count exact D8 paths in orbita-apk/src/native/tests.rs. An incorrect
# class identity selects "Wrong class" with 10 calls and 11 steps.
STEPS = (
    ("opened", 944, "main", FIRST, ((2, 2), (10, 12))),
    ("secondary", 513, "main", HELPER, ((10, 10),)),
    ("activity", 575, "main", ACTIVITY, ((11, 13),)),
    ("secondary-again", 513, "main", HELPER, ((10, 10),)),
    ("activity-again", 575, "main", ACTIVITY, ((11, 13),)),
)
ROWS = {"main": (459, ("Second DEX", "Activity"))}
WIDTHS = {FIRST: (101, 123), HELPER: (191, 215), ACTIVITY: (253, 279),
          "Second DEX": (95, 115), "Activity": (57, 75)}


def visible(frame, screen, status, previous):
    found = trace.visible(frame, screen, status, previous, rows=ROWS, widths=WIDTHS)
    if found is None or status != ACTIVITY:
        return found
    if HELPER not in previous:
        return None

    # Check the common prefix dev.orbita.classpath. before accepting the
    # longer class name. Allow one pixel of rounding when centring text.
    def prefix(points):
        left = min(x for x, _ in points)
        return {(x - left, y) for x, y in points if x - left < 150}

    a, b = prefix(previous[HELPER]), prefix(found[ACTIVITY])
    overlap = max(len(a.intersection((x + dx, y + dy) for x, y in b))
                  for dx in (-1, 0, 1) for dy in (-1, 0, 1))
    return found if min(len(a), len(b)) > 195 and 3 * overlap >= len(a) + len(b) else None


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, visible=visible, marker="CLASS_PATH_CHECK")


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-classpath-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_classpath", seed="seed-android-classpath",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
