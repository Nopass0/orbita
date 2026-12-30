#!/usr/bin/env python3
"""Check Handler cancellation and delayed delivery on two native Phone clicks."""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/mainqueue/MainQueue.apk"
SHA256 = "3a16f2e43f9ca4445812e87dbf90d13ebba4a8445b2d583399ae688ebf35c90e"
SOURCE = "/home/user/Загрузки/MainQueue.apk"
SAVED = "/home/user/Android/dev.orbita.mainqueue.apk"
PROMPT = "Test main queue"
PASS = "Queue passed"
# One Open runs the constructor and onCreate. One click must cause exactly
# three protected events in total. The cancelled copy must not run, nor
# may a second Handler cancel the immediate callback on the first Handler.
OPEN = ((2, 2), (18, 19))
CLICK = ((36, 47), (12, 17), (12, 16))
STEPS = (
    ("opened", 944, "queue", PROMPT, OPEN),
    ("delivered", 524, "queue", PASS, CLICK),
    ("again", 524, "queue", PASS, CLICK),
)
ROWS = {"queue": (524, ())}
WIDTHS = {PROMPT: (129, 152), PASS: (112, 128)}


def visible(frame, screen, status, previous):
    if len(frame) != 480 * 1040 * 3 or screen not in ROWS or status not in WIDTHS:
        return None
    found = trace.visible(frame, screen, status, previous, rows=ROWS, widths=WIDTHS)
    if found is not None and status == PASS:
        # Require a change from the prompt on both attempts. The common
        # validator also compares the result glyphs across attempts.
        if PROMPT not in previous or len(previous[PROMPT] ^ found[PASS]) < len(found[PASS]) // 2:
            return None
    return found


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, marker="MAIN_QUEUE_CHECK", visible=visible)


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-mainqueue-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_mainqueue", seed="seed-android-mainqueue",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
