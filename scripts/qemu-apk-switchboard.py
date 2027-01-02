#!/usr/bin/env python3
"""Check two native Android selection callbacks in a single phone Activity."""
from functools import partial
from pathlib import Path
from tempfile import TemporaryDirectory

import apk_phone_trace as trace

APK = trace.HERE.parent / "crates/orbita-apk/tests/switchboard/Switchboard.apk"
DIGEST = "166befb121b6e331925172a11dd08847ff94f4d86f853405770b7fc66440b6c3"
SOURCE = "/home/user/Загрузки/Switchboard.apk"
SAVED = "/home/user/Android/dev.orbita.switchboard.apk"


# Both callbacks update a separate TextView. Check the value in that
# independent label and in the adapter, including every open menu.
PLACES = ("Seoul", "Prague", "Lima")
TIMES = ("Dawn", "Noon", "Dusk")
WIDTH = dict(zip(PLACES + TIMES, (40, 51, 32, 41, 38, 35)))
PICK = ((7, 7),)
STEPS = (
    ("opened", (340, 944), ("closed", "Dusk"), "Prague", ((2, 2), (35, 44), (14, 14))),
    ("cities", (340, 208), ("cities", "Dusk"), "Prague", ()),
    ("seoul", (340, 268), ("closed", "Dusk"), "Seoul", PICK),
    ("times", (340, 314), ("times", "Dusk"), "Seoul", ()),
    ("noon", (340, 432), ("closed", "Noon"), "Seoul", PICK),
    ("cities2", (340, 208), ("cities", "Noon"), "Seoul", ()),
    ("lima", (340, 388), ("closed", "Noon"), "Lima", PICK),
    ("times2", (340, 314), ("times", "Noon"), "Lima", ()),
    ("dawn", (340, 372), ("closed", "Dawn"), "Lima", PICK),
)


def visible(frame, screen, place, previous):
    menu, shift = screen
    delta = 180 if menu == "cities" else 0
    rows = [(157, place, ""), (209, place, "value"),
            (261 + delta, shift, ""), (313 + delta, shift, "value")]
    if menu == "cities":
        rows.extend((268 + i * 60, s, "option") for i, s in enumerate(PLACES))
    if menu == "times":
        rows.extend((372 + i * 60, s, "option") for i, s in enumerate(TIMES))
    found = {}
    for y, label, kind in rows:
        points = {(x, j) for j in range(-13, 16) for x in range(50, 390)
                  if frame[3 * (480 * (y + j) + x) + 1] > 155}
        if len(points) < 75:
            return None
        lo = min(x for x, _ in points)
        hi = max(x for x, _ in points)
        if not kind and abs(lo + hi - 479) > 4:
            return None
        if kind and abs(lo - (59 if kind == "value" else 56)) > 2:
            return None
        if abs(hi - lo + 1 - WIDTH[label] - (2 if kind == "value" else 0)) > 1:
            return None
        key = kind + label
        if key in previous and len(previous[key] ^ points) > len(points) // 5:
            return None
        found[key] = points
    return found


def exercise(phone, read, wait, expected, *, arm):
    trace.exercise(phone, read, wait, expected, arm=arm, source=SOURCE, saved=SAVED,
                   digest=DIGEST, steps=STEPS, visible=visible, marker="APK_SPINNER_PASS")


def main():
    args = trace.release["parse"](trace.release["phone_arguments"](__doc__))
    with TemporaryDirectory(prefix="orbita-switchboard-") as folder:
        trace.release["check"](args, Path(folder).resolve(), APK, name="android_switchboard",
                               seed="seed-android-switchboard",
                               runner=partial(exercise, arm=args.arm),
                               source=SOURCE, saved=SAVED)


if __name__ == "__main__":
    main()
