#!/usr/bin/env python3
"""Install the signed two-DEX SessionOwner APK on an offline Orbita phone.

Compare the saved package, native events and visible controls at each tap.
Use --arm for AArch64. The default guest runs x86-64 Orbita Phone.
"""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
release, android, audit = trace.release, trace.android, trace.audit
APK = HERE.parent / "crates/orbita-apk/tests/sessionowner/SessionOwner.apk"
SHA256 = "62d19ab4cf7619033403e3088e86fe3db673349f90dec70e494f9f5aa1cb86f9"
SOURCE = "/home/user/Загрузки/SessionOwner.apk"
SAVED = "/home/user/Android/dev.orbita.sessionowner.apk"

# Each tuple groups the (gate calls, charged steps) produced by one tap.
# Both native back ends check these D8 paths in orbita-apk/src/native/tests.rs.
# finish() restores the previous view. Only Refresh rereads the shared field.
START = ((10, 12), (2, 2), (17, 21))
DETAILS = ((5, 5), (2, 2), (16, 20))
EMPTY_DETAILS = ((5, 5), (2, 2), (16, 19))
FINISH = ((5, 6),)
STEPS = (
    ("owner", 944, "home", "package", START),
    ("shared", 482, "detail", "same", DETAILS),
    ("closed", 513, "detail", "closed", ((7, 8),)),
    ("returned", 575, "home", "package", FINISH),
    ("refreshed", 544, "home", "empty", ((8, 10),)),
    ("empty-detail", 482, "detail", "empty", EMPTY_DETAILS),
    ("empty-return", 575, "home", "empty", FINISH),
    ("reopened", 606, "home", "package", ((17, 20),)),
    ("already-open", 606, "home", "package", ((16, 18),)),
    ("shared-again", 482, "detail", "same", DETAILS),
)

# The standard 480x1040 phone centres each column. The third 52px button
# and its 10px gap shift the first three home rows up by 31px.
ROWS = {"home": (428, ("inspect", "refresh", "open")),
        "detail": (459, ("close", "finish"))}
# Ink spans in Onest 600 at 21sp (status) and 18sp (buttons).
WIDTHS = {"package": (216, 274), "same": (157, 189), "closed": (132, 156),
          "empty": (92, 127), "inspect": (112, 147), "refresh": (54, 79),
          "open": (99, 132), "close": (99, 132), "finish": (125, 163)}

visible = partial(trace.visible, rows=ROWS, widths=WIDTHS)


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, visible=visible, marker="SESSION_OWNER_CHECK")


def main():
    args = release["parse"](release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-sessionowner-") as temp:
        release["check"](args, Path(temp).resolve(), APK,
                         name="android_sessionowner", seed="seed-android-sessionowner",
                         runner=partial(exercise, arm=args.arm), source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
