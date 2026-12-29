#!/usr/bin/env python3
"""Check two persistent Java objects across two DEX files offline on Orbita Phone."""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/intervals/Intervals.apk"
SHA256 = "736fa48b261957ba657525a622746e20df23044cd4e658933a8404e9000c4c43"
SOURCE = "/home/user/Загрузки/Intervals.apk"
SAVED = "/home/user/Android/dev.orbita.intervals.apk"

# Constructor, onCreate, then one callback per button. The total branch
# enters both methods. The initial and final visible states must agree.
STEPS = (
    ("lesson", 944, "Show break", "50", ((16, 20), (45, 52))),
    ("break", 582, "Show total", "15", ((20, 28),)),
    ("total", 582, "Show lesson", "65", ((26, 36),)),
    ("lesson-again", 582, "Show break", "50", ((19, 24),)),
)


def visible(frame, screen, status, previous):
    found = {}
    for label, y, low, high in [(status, 516, 28, 65), (screen, 582, 72, 132)]:
        value = trace.glyphs(frame, y)
        if value is None:
            return None
        width, mask = value
        if not low <= width <= high:
            return None
        for other, old in previous.items():
            if other.isdigit() != label.isdigit():
                continue
            difference = len(mask ^ old)
            if (other == label and difference > len(old) // 5) or (
                    other != label and difference < len(old) // 4):
                return None
        found[label] = mask
    return found


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, visible=visible, marker="INTERVALS_CHECK")


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-intervals-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_intervals", seed="seed-android-intervals",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
