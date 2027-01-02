#!/usr/bin/env python3
"""Install the signed Orders APK, then tap an immutable private Activity action.

Only an explicit tap in the system shade may run DetailActivity. Both the
protected native trace and visible screens are checked on a disposable disk.
"""
from functools import partial
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory

import apk_phone_trace as trace

HERE = Path(__file__).resolve().parent
APK = HERE.parent / "crates/orbita-apk/tests/pending/Pending.apk"
DIGEST = "e0b83fd0596f7272de2b835a7def1b273eb52019982c5f92b3e4346ad5a15291"
SOURCE = "/home/user/Загрузки/Pending.apk"
SAVED = "/home/user/Android/dev.orbita.pending.apk"
service_sheet = runpy.run_path(str(HERE / "qemu-apk-services.py"))["visible"]

STEPS = (
    ("opened", 944, "orders", "Order 24", ((2, 2), (10, 13))),
    ("request", 544, "permission", "Post permission", ((7, 9),)),
    ("posted", (348, 940), "orders", "Tap the notification", ((40, 52),)),
    # The APK has no button that launches the private screen.
    ("detail", (180, 234), "detail", "Order 24 ready", ((2, 2), (3, 4))),
    ("returned", (36, 90), "orders", "Tap the notification", ()),
)
WIDTHS = {
    "Order 24": (62, 104),
    "Notify": (42, 75),
    "Tap the notification": (145, 219),
    "Order 24 ready": (111, 162),
    "Collect at desk 6": (111, 180),
}


def visible(frame, screen, status, previous):
    if screen == "permission":
        return service_sheet(frame, screen, status, previous)
    if screen == "orders":
        return trace.visible(frame, screen, status, previous,
                             rows={"orders": (490, ("Notify",))}, widths=WIDTHS)
    found = {}
    for label, y in ((status, 498), ("Collect at desk 6", 544)):
        value = trace.glyphs(frame, y)
        low, high = WIDTHS[label]
        if value is None or not low <= value[0] <= high:
            return None
        found[label] = value[1]
    return found


def exercise(phone, read, wait, expected, *, arm):
    panels = {}

    def snapshot(name):
        if name not in ("opened", "posted", "returned"):
            return
        current = phone.frame(name + "-screen")
        phone.swipe(37, 12, 49, 703)
        phone.settle(2)
        panels[name] = phone.frame(name + "-shade", lambda f: trace.fraction(
            f, current, (11, 680, 468, 982), 25) > 0.60)
        if name == "posted":
            # Keep the shade open for the next measured tap.
            return
        phone.swipe(238, 1024, 240, 536)
        phone.settle(2)
        phone.frame(name + "-resume", lambda f: trace.fraction(
            f, current, (30, 350, 456, 672), 35) < 0.015)

    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=DIGEST, steps=STEPS, visible=visible, snapshot=snapshot,
                   marker="PENDING_NATIVE_PASS")
    # Compare the same Activity before and after the user followed the
    # system notification. Neither Back nor pulling the shade may run DEX.
    area = (23, 215, 457, 535)
    for label in ("opened", "returned"):
        trace.require(trace.fraction(panels[label], panels["posted"], area, 45) > 0.004,
                      f"unexpected order card in {label} shade")
    trace.require(trace.fraction(panels["opened"], panels["returned"], area, 45) < 0.013,
                  "auto-cancel left a card in the notification center")


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with TemporaryDirectory(prefix="orbita-pending-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_pending",
                               seed="seed-android-pending", runner=partial(exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
