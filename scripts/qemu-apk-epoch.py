#!/usr/bin/env python3
"""Open a signed private-provider APK twice through protected Orbita Phone starts."""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/epoch/Epoch.apk"
SHA256 = "c159643cc92825e2e7c95d9dbbb873dc10d462552d05d8ab61d63a51a47bb097"
SOURCE = "/home/user/Загрузки/Epoch.apk"
SAVED = "/home/user/Android/dev.orbita.epoch.apk"
PASS = "Provider ready"
# The single provider event includes <clinit>, ClockSample.<init>,
# the provider constructor, onCreate and all three long comparisons.
START = ((33, 44), (2, 2), (7, 9))
STEPS = (("opened", 944, "notice", PASS, START), ("reopened", 944, "notice", PASS, START))


def visible(frame, screen, status, previous):
    if len(frame) != 480 * 1040 * 3 or screen != "notice" or status != PASS:
        return None
    return trace.visible(frame, screen, status, previous, rows={"notice": (524, ())},
                         text_view=True, widths={PASS: (107, 112)})


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, marker="EPOCH_CHECK", visible=visible)


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-epoch-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_epoch", seed="seed-android-epoch",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
