#!/usr/bin/env python3
"""Verify class identity, class names and the protected TypeNames trace.

The Activity in classes.dex compares its dynamic type with a class literal.
The custom Application in classes2.dex verifies its context before the UI.
Use --arm for AArch64. The default guest runs x86-64 Orbita Phone.
"""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/typenames/TypeNames.apk"
SHA256 = "a7a2605321a1e869253f07fd01786890ac756abcb4696a45fbc6d3eb2a15e11d"
SOURCE = "/home/user/Загрузки/TypeNames.apk"
SAVED = "/home/user/Android/dev.orbita.typenames.apk"
ACTIVITY = "dev.orbita.typenames.NameActivity"
APPLICATION = "dev.orbita.typenames.NameApplication"
STRING = "java.lang.String"

# The opening event includes the ignored getClass call. A wrong class
# skips getName and selects a literal, changing both pixels and accounting.
STEPS = (
    ("activity", 944, "main", ACTIVITY, ((7, 7), (2, 2), (16, 21))),
    ("application", 482, "main", APPLICATION, ((10, 12),)),
    ("activity-again", 544, "main", ACTIVITY, ((8, 10),)),
    ("string", 606, "main", STRING, ((10, 12),)),
    ("application-again", 482, "main", APPLICATION, ((10, 12),)),
)
ROWS = {"main": (428, ("Application", "Activity", "String"))}
# Onest 400 at 16sp for the result, Onest 600 at 18sp for all buttons.
WIDTHS = {ACTIVITY: (253, 277), APPLICATION: (280, 305), STRING: (103, 125),
          "Application": (85, 106), "Activity": (57, 75), "String": (44, 56)}


def same_prefix(first, second):
    """Compare the common left part of the two centred package names."""
    def prefix(points):
        start = min(x for x, _ in points)
        return {(x - start, y) for x, y in points if x - start < 172}

    a, b = prefix(first), prefix(second)
    # Tolerate one pixel of origin rounding on each axis. Fill colour,
    # panel edges and the unrelated clock cannot supply matching letters.
    overlap = max(len(a.intersection((x + dx, y + dy) for x, y in b))
                  for dx in (-1, 0, 1) for dy in (-1, 0, 1))
    return min(len(a), len(b)) > 220 and 3 * overlap >= len(a) + len(b)


def visible(frame, screen, status, previous):
    found = trace.visible(frame, screen, status, previous, rows=ROWS, widths=WIDTHS)
    if found is None:
        return None
    if status == APPLICATION and (ACTIVITY not in previous or
                                  not same_prefix(previous[ACTIVITY], found[APPLICATION])):
        return None
    return found


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, visible=visible, marker="TYPE_NAMES_CHECK")


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-typenames-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_typenames", seed="seed-android-typenames",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
