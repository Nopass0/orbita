#!/usr/bin/env python3
"""Exercise class identity and two overloaded methods across two signed DEX files.

The first DEX compares loadClass with a const-class literal, then calls
the byte[] and int[] overloads in classes2.dex in separate tap events.
Use --arm for AArch64. The default guest runs x86-64 Orbita Phone.
"""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/classlinks/ClassLinks.apk"
SHA256 = "9828ad19b872b7ee118ba268f3d1e8178b413717a8ffdbde34e86cca8445caf6"
SOURCE = "/home/user/Загрузки/ClassLinks.apk"
SAVED = "/home/user/Android/dev.orbita.classlinks.apk"
FIRST, BYTES, INTS = "Choose an array", "No bytes", "Three integers"

# The counts include calls and returns of both overloaded helpers. A wrong
# identity skips the helper. Its visible error also has a different width.
STEPS = (
    ("opened", 944, "main", FIRST, ((2, 2), (10, 12))),
    ("bytes", 513, "main", BYTES, ((15, 24),)),
    ("integers", 575, "main", INTS, ((17, 28),)),
    ("bytes-again", 513, "main", BYTES, ((15, 24),)),
    ("integers-again", 575, "main", INTS, ((17, 28),)),
)
ROWS = {"main": (459, ("Byte array", "Integer array"))}
WIDTHS = {FIRST: (115, 132), BYTES: (61, 78), INTS: (100, 114),
          "Byte array": (81, 100), "Integer array": (102, 122)}


def visible(frame, screen, status, previous):
    return trace.visible(frame, screen, status, previous, rows=ROWS, widths=WIDTHS)


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, visible=visible, marker="CLASS_LINKS_CHECK")


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-classlinks-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK,
                               name="android_classlinks", seed="seed-android-classlinks",
                               runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
