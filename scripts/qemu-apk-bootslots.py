#!/usr/bin/env python3
"""Check a signed Application's pre-super fields and second DEX offline on Orbita Phone."""
from functools import partial
from pathlib import Path
import tempfile

import apk_phone_trace as trace

ROOT = Path(__file__).resolve().parents[1]
APK = ROOT / "crates/orbita-apk/tests/bootslots/BootSlots.apk"
SOURCE = "/home/user/Загрузки/BootSlots.apk"
SAVED = "/home/user/Android/dev.orbita.bootslots.apk"
SHA256 = "70e05f05b4e2bca7e24f246a63bce23e7fa90b8ab076488e1963057394436074"
# Application constructor and onCreate form one event. The next two are
# the Activity constructor and its onCreate. The guest checks both opens.
START = ((14, 17), (2, 2), (17, 21))
STEPS = (
    ("opened", 944, "home", "package", START),
    ("cleared", 513, "home", "empty", ((13, 16),)),
    ("recovered", 575, "home", "package", ((17, 20),)),
    ("cleared-again", 513, "home", "empty", ((13, 16),)),
    ("reopened", 944, "home", "package", START),
)
ROWS = {"home": (459, ("clear", "open"))}
WIDTHS = {"package": (185, 218), "empty": (97, 119), "clear": (101, 125), "open": (103, 127)}


def visible(frame, screen, status, previous):
    if len(frame) != 480 * 1040 * 3:
        return None
    found = trace.visible(frame, screen, status, previous, rows=ROWS, widths=WIDTHS)
    # Both buttons have similar widths. Only "Open session" has a descender.
    if found and max(y for _, y in found["clear"]) < max(y for _, y in found["open"]):
        return found
    return None


def snapshot(read, stage):
    trace.require(read("/home/user/Android/.storage/dev.orbita.bootslots.prs") is None,
                  f"unexpected private storage at {stage}")


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=SHA256, steps=STEPS, visible=visible, marker="BOOTSLOTS_CHECK",
                   snapshot=partial(snapshot, read))


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with tempfile.TemporaryDirectory(prefix="orbita-bootslots-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_bootslots",
                               seed="seed-android-bootslots", runner=partial(exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
