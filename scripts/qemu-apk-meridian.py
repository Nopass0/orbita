#!/usr/bin/env python3
"""Run the same instant across UTC, Nepal and the clean OS profile."""
from functools import partial
from pathlib import Path
from tempfile import TemporaryDirectory

import apk_phone_trace as trace

APK = Path(__file__).resolve().parents[1] / "crates/orbita-apk/tests/meridian/Meridian.apk"
SHA256 = "2470a6efd300586af44c583a649d480f6d1a67e10417255ac97d83b5c7960d11"
SOURCE = "/home/user/Загрузки/Meridian.apk"
SAVED = "/home/user/Android/dev.orbita.meridian.apk"
UTC = "2024-2-29   23:30"
NEPAL = "2024-3-1   5:15"
STEPS = (
    ("opened", 944, "clock", "Departure time", ((5, 6), (10, 12))),
    ("utc", 482, "clock", UTC, ((70, 85),)),
    ("nepal", 544, "clock", NEPAL, ((66, 83),)),
    ("local", 606, "clock", UTC, ((65, 80),)),
    ("utc-again", 482, "clock", UTC, ((64, 78),)),
)
WIDTHS = {"UTC": (24, 45), "Nepal": (34, 62), "Local time": (65, 101),
          "Departure time": (92, 133), UTC: (118, 160), NEPAL: (95, 143)}


def visible(frame, screen, status, previous):
    found = trace.visible(frame, screen, status, previous,
                          rows={"clock": (428, ("UTC", "Nepal", "Local time"))}, widths=WIDTHS)
    if found is not None and status == NEPAL and UTC in previous:
        if len(found[NEPAL] ^ previous[UTC]) < len(previous[UTC]) // 3:
            return None
    return found


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    runner = partial(trace.exercise, arm=args.arm, source=SOURCE, saved=SAVED, digest=SHA256,
                     steps=STEPS, visible=visible, marker="MERIDIAN_NATIVE_PASS")
    with TemporaryDirectory(prefix="orbita-meridian-") as temp:
        trace.release["check"](args, Path(temp).resolve(), APK, name="android_meridian",
                               seed="seed-android-meridian", runner=runner, source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
