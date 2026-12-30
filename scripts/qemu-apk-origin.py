#!/usr/bin/env python3
"""Check a signed ProviderInfo authority twice before the first Activity opens."""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/origin/Origin.apk"
SHA256 = "223cc5a027d4e3b13f36c91f79051ec3f7ce7b103b903a41352d30c13247e3ab"
SOURCE = "/home/user/Загрузки/Origin.apk"
SAVED = "/home/user/Android/dev.orbita.origin.apk"
PASS = "Authority OK"
# The same three clocks as Epoch, plus the null guard, the authority
# comparison and the inherited attachInfo invoking onCreate synchronously.
START = ((42, 55), (2, 2), (7, 9))
STEPS = (("opened", 944, "notice", PASS, START), ("reopened", 944, "notice", PASS, START))


def visible(frame, screen, status, previous):
    if len(frame) != 480 * 1040 * 3 or screen != "notice" or status != PASS:
        return None
    return trace.visible(frame, screen, status, previous, rows={"notice": (524, ())},
                         text_view=True, widths={PASS: (89, 106)})


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, marker="ORIGIN_CHECK", visible=visible)


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-origin-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_origin", seed="seed-android-origin",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
