#!/usr/bin/env python3
"""Read real wall and monotonic clocks in two protected Phone button callbacks."""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/timepiece/Timepiece.apk"
SHA256 = "e9c471133bfd8c52b6c4d783d13769bf11baa3ce451591910c9a32cb51c81ea8"
SOURCE = "/home/user/Загрузки/Timepiece.apk"
SAVED = "/home/user/Android/dev.orbita.timepiece.apk"
PROMPT = "Read system clocks"
PASS = "Clock check passed"
# Only the sixth branch must be taken. The last failure path runs two
# extra gotos, while earlier failures take a shorter path.
STEPS = (
    ("opened", 944, "clock", PROMPT, ((2, 2), (12, 14))),
    ("sampled", 524, "clock", PASS, ((16, 30),)),
    ("again", 524, "clock", PASS, ((16, 30),)),
)
ROWS = {"clock": (524, ())}
WIDTHS = {PROMPT: (162, 178), PASS: (162, 178)}


def visible(frame, screen, status, previous):
    if len(frame) != 480 * 1040 * 3 or screen not in ROWS or status not in WIDTHS:
        return None
    found = trace.visible(frame, screen, status, previous, rows=ROWS, widths=WIDTHS)
    if found is not None and status == PASS:
        # The prompt and success label have the same width. Demand an
        # actual text change, and then an identical second success mask.
        if PROMPT not in previous or len(previous[PROMPT] ^ found[PASS]) < len(found[PASS]) // 2:
            return None
    return found


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, marker="TIMEPIECE_CHECK", visible=visible)


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-timepiece-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_timepiece", seed="seed-android-timepiece",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
